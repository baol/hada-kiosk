//! Colours for the light colour sliders' tracks, as Home Assistant draws them.

/// A colour temperature as RGB (HA's `temperature2rgb`, after Tanner Helland).
pub fn kelvin_to_rgb(kelvin: f64) -> [u8; 3] {
    let t = kelvin / 100.0;
    let red = if t <= 66.0 {
        255.0
    } else {
        329.698727446 * (t - 60.0).powf(-0.1332047592)
    };
    let green = if t <= 66.0 {
        99.4708025861 * t.ln() - 161.1195681661
    } else {
        288.1221695283 * (t - 60.0).powf(-0.0755148492)
    };
    let blue = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.5177312231 * (t - 10.0).ln() - 305.0447927307
    };
    [red, green, blue].map(|c| c.round().clamp(0.0, 255.0) as u8)
}

/// Hue (0–360) and saturation (0–100) at full brightness, as RGB.
pub fn hs_to_rgb(hue: f64, sat: f64) -> [u8; 3] {
    let h = hue.rem_euclid(360.0) / 60.0;
    let s = (sat / 100.0).clamp(0.0, 1.0);
    let c = s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = 1.0 - c;
    [r, g, b].map(|v| ((v + m) * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kelvin_runs_warm_to_cool() {
        let warm = kelvin_to_rgb(2000.0);
        let white = kelvin_to_rgb(6600.0);
        let cool = kelvin_to_rgb(9000.0);
        assert_eq!(warm[0], 255);
        assert!(warm[2] < 100, "{warm:?}");
        assert!(white.iter().all(|c| *c > 240), "{white:?}");
        assert!(cool[2] == 255 && cool[0] < 240, "{cool:?}");
    }

    #[test]
    fn hue_and_saturation() {
        assert_eq!(hs_to_rgb(0.0, 100.0), [255, 0, 0]);
        assert_eq!(hs_to_rgb(120.0, 100.0), [0, 255, 0]);
        assert_eq!(hs_to_rgb(240.0, 100.0), [0, 0, 255]);
        assert_eq!(hs_to_rgb(360.0, 100.0), [255, 0, 0]);
        assert_eq!(hs_to_rgb(200.0, 0.0), [255, 255, 255]);
    }
}
