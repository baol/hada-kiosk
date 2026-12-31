//! A light's favourite colours (`light-color-favorites`) and a cover's
//! favourite positions, as Home Assistant keeps them in the entity registry
//! (`options.light.favorite_colors`, `options.cover.favorite_positions`).

use crate::color::{hs_to_rgb, kelvin_to_rgb};
use crate::domain;
use crate::model::ModeList;
use crate::state::EntityState;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// One favourite: what `light.turn_on` gets, in one of HA's colour forms.
#[derive(Debug, Clone, PartialEq)]
pub enum LightColor {
    Kelvin(u32),
    Hs(f64, f64),
    Rgb([u8; 3]),
    Rgbw([u8; 4]),
    Rgbww([u8; 5]),
    Xy(f64, f64),
}

/// The registry entries of the lights asked for. A light with an entry has
/// its favourites (`Some`), or none set (`None`: HA's defaults); a light
/// missing here has no entry, and HA shows it no favourites.
pub type FavoriteColors = HashMap<String, Option<Vec<LightColor>>>;

/// The favourite positions of a cover; `None`: HA's defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoverPositions {
    pub position: Option<Vec<u8>>,
    pub tilt: Option<Vec<u8>>,
}

/// What the entity registry holds for the tiles' features.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityOptions {
    pub colors: FavoriteColors,
    /// Of covers and valves.
    pub covers: HashMap<String, CoverPositions>,
    /// The durations offered for a timer, in seconds.
    pub timers: HashMap<String, Vec<u32>>,
    /// Locks and alarms with a default code (the code itself is not kept):
    /// Home Assistant adds it to a call without one.
    pub with_code: HashSet<String>,
}

impl EntityOptions {
    /// The modes a feature offers: those of the state, or a timer's presets.
    pub fn modes(
        &self,
        entity_id: &str,
        st: &EntityState,
        list: ModeList,
        only: &[String],
    ) -> Vec<String> {
        if list == ModeList::TimerPreset {
            let presets = self.timers.get(entity_id).into_iter().flatten();
            return presets.map(u32::to_string).collect();
        }
        domain::offered_modes(st, list, only)
    }

    /// Whether a button of an alarm or lock does nothing now: the command does
    /// not apply, or it needs a code, which hada cannot ask for.
    pub fn mode_disabled(
        &self,
        entity_id: &str,
        st: &EntityState,
        list: ModeList,
        mode: &str,
    ) -> bool {
        !domain::command_applies(st, list, mode)
            || (domain::needs_code(st, list, mode) && !self.with_code.contains(entity_id))
    }

    /// The favourite positions a cover offers, of its tilt or of itself. As in
    /// HA, the defaults also without a registry entry.
    pub fn positions_for(&self, entity_id: &str, tilt: bool) -> Vec<u8> {
        self.covers
            .get(entity_id)
            .and_then(|c| if tilt { &c.tilt } else { &c.position }.clone())
            .unwrap_or_else(|| vec![0, 25, 75, 100])
    }
}

/// `favorite_positions`: within 0–100, each once.
fn positions(v: Option<&Value>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for p in v?.as_array()?.iter().filter_map(Value::as_f64) {
        let p = p.round().clamp(0.0, 100.0) as u8;
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Some(out)
}

impl LightColor {
    /// One entry of `favorite_colors`, e.g. `{"hs_color": [30, 80]}`.
    pub fn from_json(v: &Value) -> Option<LightColor> {
        let o = v.as_object()?;
        let nums = |key: &str| -> Option<Vec<f64>> {
            o.get(key)?.as_array()?.iter().map(Value::as_f64).collect()
        };
        let bytes = |key: &str| -> Option<Vec<u8>> {
            Some(
                nums(key)?
                    .iter()
                    .map(|c| c.round().clamp(0.0, 255.0) as u8)
                    .collect(),
            )
        };
        if let Some(k) = o.get("color_temp_kelvin").and_then(Value::as_f64) {
            return Some(LightColor::Kelvin(k.round() as u32));
        }
        if let Some([h, s]) = nums("hs_color").as_deref() {
            return Some(LightColor::Hs(*h, *s));
        }
        if let Some([x, y]) = nums("xy_color").as_deref() {
            return Some(LightColor::Xy(*x, *y));
        }
        if let Some(b) = bytes("rgbww_color") {
            return b.try_into().ok().map(LightColor::Rgbww);
        }
        if let Some(b) = bytes("rgbw_color") {
            return b.try_into().ok().map(LightColor::Rgbw);
        }
        if let Some(b) = bytes("rgb_color") {
            return b.try_into().ok().map(LightColor::Rgb);
        }
        None
    }

    /// The field and value for `light.turn_on`.
    pub fn service_data(&self) -> (&'static str, Value) {
        match self {
            LightColor::Kelvin(k) => ("color_temp_kelvin", json!(k)),
            LightColor::Hs(h, s) => ("hs_color", json!([h, s])),
            LightColor::Rgb(c) => ("rgb_color", json!(c)),
            LightColor::Rgbw(c) => ("rgbw_color", json!(c)),
            LightColor::Rgbww(c) => ("rgbww_color", json!(c)),
            LightColor::Xy(x, y) => ("xy_color", json!([x, y])),
        }
    }

    /// The colour its button shows.
    pub fn display_rgb(&self) -> [u8; 3] {
        // White channels lighten the colour towards white.
        let whiten = |c: [u8; 3], w: u8| {
            c.map(|v| (v as f64 + w as f64 * (255.0 - v as f64) / 255.0).round() as u8)
        };
        match self {
            LightColor::Kelvin(k) => kelvin_to_rgb(*k as f64),
            LightColor::Hs(h, s) => hs_to_rgb(*h, *s),
            LightColor::Rgb(c) => *c,
            LightColor::Rgbw([r, g, b, w]) => whiten([*r, *g, *b], *w),
            LightColor::Rgbww([r, g, b, cw, ww]) => whiten([*r, *g, *b], cw.max(ww).to_owned()),
            LightColor::Xy(x, y) => xy_to_rgb(*x, *y),
        }
    }
}

/// CIE xy at full brightness, as sRGB (the conversion HA's lights use).
fn xy_to_rgb(x: f64, y: f64) -> [u8; 3] {
    if y <= 0.0 {
        return [255, 255, 255];
    }
    let (cx, cy, cz) = (x / y, 1.0, (1.0 - x - y) / y);
    let lin = [
        cx * 3.2406 - cy * 1.5372 - cz * 0.4986,
        -cx * 0.9689 + cy * 1.8758 + cz * 0.0415,
        cx * 0.0557 - cy * 0.2040 + cz * 1.0570,
    ]
    .map(|v: f64| v.max(0.0));
    let gamma = lin.map(|v| {
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    });
    let max = gamma.iter().cloned().fold(0.0, f64::max).max(1e-9);
    gamma.map(|v| (v / max * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// HA's `computeDefaultFavoriteColors`: 4 colour temperatures across the
/// light's range (or across 2000–6500 K as RGB for a colour-only light),
/// then 4 colours for a colour light.
pub fn default_colors(st: &EntityState) -> Vec<LightColor> {
    const COUNT: u32 = 4;
    let mut out = Vec::new();
    let temp = domain::light_supports_color_temp(st);
    let color = domain::light_supports_color(st);
    let spread = |min: f64, max: f64| {
        (0..COUNT).map(move |i| (min + (max - min) * i as f64 / (COUNT - 1) as f64).round())
    };
    if temp {
        let (min, max) = domain::kelvin_range(st);
        out.extend(spread(min, max).map(|k| LightColor::Kelvin(k as u32)));
    } else if color {
        out.extend(spread(2000.0, 6500.0).map(|k| LightColor::Rgb(kelvin_to_rgb(k))));
    }
    if color {
        for c in [
            [127, 172, 255], // blue
            [215, 150, 255], // purple
            [255, 158, 243], // pink
            [255, 110, 84],  // red
        ] {
            out.push(LightColor::Rgb(c));
        }
    }
    out
}

/// The favourites a light offers: its own, HA's defaults when it has an
/// entry with none set, else nothing.
pub fn colors_for(
    favorites: &FavoriteColors,
    entity_id: &str,
    st: Option<&EntityState>,
) -> Vec<LightColor> {
    match (favorites.get(entity_id), st) {
        (Some(Some(list)), _) => list.clone(),
        (Some(None), Some(st)) => default_colors(st),
        _ => Vec::new(),
    }
}

/// The result of `config/entity_registry/get_entries`: entity id → entry
/// (`null` for an entity without one).
pub fn from_registry_entries(v: &Value) -> EntityOptions {
    let Some(entries) = v.as_object() else {
        return EntityOptions::default();
    };
    let covers = entries
        .iter()
        .filter(|(id, e)| matches!(domain::domain_of(id), "cover" | "valve") && e.is_object())
        .map(|(id, e)| {
            let domain = domain::domain_of(id);
            let list = |key: &str| positions(e.pointer(&format!("/options/{domain}/{key}")));
            let c = CoverPositions {
                position: list("favorite_positions"),
                tilt: list("favorite_tilt_positions"),
            };
            (id.clone(), c)
        })
        .collect();
    let colors = entries
        .iter()
        .filter(|(id, e)| domain::domain_of(id) == "light" && e.is_object())
        .map(|(id, e)| {
            let list = e
                .pointer("/options/light/favorite_colors")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(LightColor::from_json).collect());
            (id.clone(), list)
        })
        .collect();
    let with_code = entries
        .iter()
        .filter(|(id, e)| {
            let code = format!("/options/{}/default_code", domain::domain_of(id));
            let code = e.pointer(&code).and_then(Value::as_str);
            code.is_some_and(|c| !c.is_empty())
        })
        .map(|(id, _)| id.clone())
        .collect();
    let timers = entries
        .iter()
        .filter_map(|(id, e)| {
            let list = e.pointer("/options/timer/presets")?.as_array()?;
            let mut out: Vec<u32> = Vec::new();
            for p in list.iter().filter_map(Value::as_f64).map(|p| p as u32) {
                if p > 0 && !out.contains(&p) {
                    out.push(p);
                }
            }
            Some((id.clone(), out))
        })
        .collect();
    EntityOptions {
        timers,
        colors,
        covers,
        with_code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(modes: Value) -> EntityState {
        EntityState::new("on")
            .with_attr("supported_color_modes", modes)
            .with_attr("min_color_temp_kelvin", json!(2700))
            .with_attr("max_color_temp_kelvin", json!(6000))
    }

    #[test]
    fn defaults_as_ha_builds_them() {
        let both = default_colors(&light(json!(["color_temp", "hs"])));
        assert_eq!(both.len(), 8);
        assert_eq!(both[0], LightColor::Kelvin(2700));
        assert_eq!(both[3], LightColor::Kelvin(6000));
        assert_eq!(both[4], LightColor::Rgb([127, 172, 255]));
        let temp = default_colors(&light(json!(["color_temp"])));
        assert_eq!(temp.len(), 4);
        let colour = default_colors(&light(json!(["xy"])));
        assert_eq!(colour.len(), 8);
        assert!(
            matches!(colour[0], LightColor::Rgb(_)),
            "temperatures as RGB"
        );
        assert!(default_colors(&light(json!(["onoff"]))).is_empty());
    }

    #[test]
    fn registry_entries() {
        let v = json!({
            "light.a": {"options": {"light": {"favorite_colors": [
                {"color_temp_kelvin": 2700}, {"hs_color": [30, 80]}, {"rgb_color": [255, 0, 80]},
                {"rgbw_color": [0, 0, 255, 128]}, {"rgbww_color": [255, 0, 0, 10, 20]},
                {"xy_color": [0.17, 0.7]}, {"unknown": 1}
            ]}}},
            "light.b": {"options": {}},
            "light.c": null
        });
        let f = from_registry_entries(&v).colors;
        let a = f["light.a"].as_ref().unwrap();
        assert_eq!(a.len(), 6, "the unknown form is skipped");
        assert_eq!(a[1], LightColor::Hs(30.0, 80.0));
        assert_eq!(a[3], LightColor::Rgbw([0, 0, 255, 128]));
        assert_eq!(f["light.b"], None);
        assert!(!f.contains_key("light.c"));
        let st = light(json!(["hs"]));
        assert_eq!(colors_for(&f, "light.a", Some(&st)).len(), 6);
        assert_eq!(colors_for(&f, "light.b", Some(&st)).len(), 8, "defaults");
        assert!(
            colors_for(&f, "light.c", Some(&st)).is_empty(),
            "no entry: none"
        );
    }

    #[test]
    fn service_data_and_display() {
        assert_eq!(
            LightColor::Kelvin(3000).service_data(),
            ("color_temp_kelvin", json!(3000))
        );
        assert_eq!(
            LightColor::Xy(0.3, 0.3).service_data(),
            ("xy_color", json!([0.3, 0.3]))
        );
        assert_eq!(LightColor::Hs(120.0, 100.0).display_rgb(), [0, 255, 0]);
        assert_eq!(
            LightColor::Rgbw([0, 0, 0, 255]).display_rgb(),
            [255, 255, 255]
        );
        let green = LightColor::Xy(0.17, 0.7).display_rgb();
        assert!(green[1] == 255 && green[0] < 100, "{green:?}");
    }
}
