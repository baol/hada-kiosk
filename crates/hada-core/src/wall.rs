//! `custom:apple-music-wall-card`: a wall of album / playlist covers published
//! by apple-music-mqtt in the `items` attribute of a sensor. A tap publishes the
//! item to the service's play topic through `mqtt.publish`, as the browser card does.

use crate::actions::ServiceCall;
use crate::state::EntityState;
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// Defaults of the browser card.
pub const DEFAULT_TOPIC: &str = "apple-music-mqtt/apple_music/play/set";
pub const DEFAULT_NOW_PLAYING: &str = "sensor.apple_music_now_playing";
pub const DEFAULT_TILE: u32 = 120;

/// Covers are decoded at most this many pixels wide or high.
pub const THUMB_SIDE: u32 = 160;

/// One cover on the wall.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WallItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
}

impl WallItem {
    /// First letter of the name, shown when there is no cover.
    pub fn initial(&self) -> String {
        self.name
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".into())
    }

    /// The cover URL to download: a thumbnail of `THUMB_SIDE` pixels when the
    /// URL is an Apple artwork one (`…/300x300bb.jpg`), which any size can be
    /// asked from; other URLs as they are.
    pub fn thumb_url(&self) -> Option<String> {
        let url = self.cover.as_deref().filter(|u| !u.is_empty())?;
        Some(thumb_url(url, THUMB_SIDE))
    }
}

/// `…/300x300bb.jpg` → `…/160x160bb.jpg`; anything else unchanged.
pub fn thumb_url(url: &str, side: u32) -> String {
    let Some((base, file)) = url.rsplit_once('/') else {
        return url.to_string();
    };
    let Some((size, rest)) = file.split_once("bb.") else {
        return url.to_string();
    };
    let Some((w, h)) = size.split_once('x') else {
        return url.to_string();
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(w) || !digits(h) || !url.contains("mzstatic.com/") {
        return url.to_string();
    }
    format!("{base}/{side}x{side}bb.{rest}")
}

/// The `items` attribute of the wall's sensor; malformed entries are skipped.
pub fn items(st: &EntityState) -> Vec<WallItem> {
    match st.attributes.get("items") {
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| WallItem::deserialize(v).ok())
            .filter(|i| !i.id.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// The item playing now: the `source_id` attribute of the now-playing sensor.
pub fn current_id(now_playing: Option<&EntityState>) -> Option<String> {
    now_playing?
        .attr_str("source_id")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `mqtt.publish` of `{"kind","id","name"}` to the play topic; no target.
pub fn play_call(topic: &str, item: &WallItem) -> ServiceCall {
    let payload = json!({ "kind": item.kind, "id": item.id, "name": item.name }).to_string();
    ServiceCall::untargeted("mqtt", "publish")
        .with("topic", json!(topic))
        .with("payload", json!(payload))
}

/// A small least-recently-used map: decoded covers, so memory stays bounded
/// however long the wall is.
pub struct Lru<K, V> {
    cap: usize,
    map: HashMap<K, V>,
    /// Keys, least recently used first.
    order: VecDeque<K>,
}

impl<K: Eq + Hash + Clone, V> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru {
            cap: cap.max(1),
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn contains(&self, k: &K) -> bool {
        self.map.contains_key(k)
    }

    /// The value, marked as just used.
    pub fn get(&mut self, k: &K) -> Option<&V> {
        if self.map.contains_key(k) {
            self.touch(k);
        }
        self.map.get(k)
    }

    /// Insert or replace; returns the keys evicted to stay within capacity.
    pub fn insert(&mut self, k: K, v: V) -> Vec<K> {
        self.map.insert(k.clone(), v);
        self.touch(&k);
        let mut evicted = Vec::new();
        while self.map.len() > self.cap {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if self.map.remove(&old).is_some() {
                evicted.push(old);
            }
        }
        evicted
    }

    fn touch(&mut self, k: &K) {
        if self.order.back() == Some(k) {
            return;
        }
        if let Some(pos) = self.order.iter().position(|x| x == k) {
            self.order.remove(pos);
        }
        self.order.push_back(k.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_items_and_current() {
        let st = EntityState::new("3").with_attr(
            "items",
            json!([
                {"kind": "album", "id": "l.1", "name": "Paper Boats", "artist": "Mina", "cover": "https://is1-ssl.mzstatic.com/image/thumb/Music/x/300x300bb.jpg"},
                {"kind": "playlist", "id": "p.2", "name": "  émotions", "artist": null, "cover": null},
                {"kind": "album", "name": "no id"},
                "garbage"
            ]),
        );
        let items = items(&st);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].artist.as_deref(), Some("Mina"));
        assert_eq!(
            items[0].thumb_url().as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/Music/x/160x160bb.jpg")
        );
        assert_eq!(items[1].initial(), "É");
        assert_eq!(items[1].thumb_url(), None);
        assert!(super::items(&EntityState::new("0")).is_empty());

        let np = EntityState::new("Song").with_attr("source_id", json!("p.2"));
        assert_eq!(current_id(Some(&np)).as_deref(), Some("p.2"));
        assert_eq!(current_id(Some(&EntityState::new("idle"))), None);
        assert_eq!(current_id(None), None);
    }

    #[test]
    fn thumbnail_urls() {
        let u = "https://is1-ssl.mzstatic.com/image/thumb/Music/v4/ab/cd/300x300bb.jpg";
        assert_eq!(
            thumb_url(u, 160),
            "https://is1-ssl.mzstatic.com/image/thumb/Music/v4/ab/cd/160x160bb.jpg"
        );
        for other in [
            "https://example.com/a/300x300bb.jpg",
            "https://is1-ssl.mzstatic.com/image/thumb/cover.jpg",
            "/api/image_proxy/image.x",
        ] {
            assert_eq!(thumb_url(other, 160), other);
        }
    }

    #[test]
    fn play_call_is_untargeted_mqtt_publish() {
        let item = WallItem {
            kind: "album".into(),
            id: "l.abc".into(),
            name: "Slow \"Rivers\"".into(),
            artist: Some("Tessellate".into()),
            cover: None,
        };
        let c = play_call(DEFAULT_TOPIC, &item);
        assert_eq!((c.domain.as_str(), c.service.as_str()), ("mqtt", "publish"));
        assert_eq!(c.target, None);
        assert_eq!(c.service_data["topic"], json!(DEFAULT_TOPIC));
        let payload: serde_json::Value =
            serde_json::from_str(c.service_data["payload"].as_str().unwrap()).unwrap();
        assert_eq!(
            payload,
            json!({"kind": "album", "id": "l.abc", "name": "Slow \"Rivers\""})
        );
    }

    #[test]
    fn lru_evicts_least_recently_used() {
        let mut c = Lru::new(2);
        assert!(c.insert("a", 1).is_empty());
        assert!(c.insert("b", 2).is_empty());
        assert_eq!(c.get(&"a"), Some(&1)); // b is now the oldest
        assert_eq!(c.insert("c", 3), vec!["b"]);
        assert!(c.contains(&"a") && c.contains(&"c") && !c.contains(&"b"));
        assert_eq!(
            c.insert("a", 10),
            Vec::<&str>::new(),
            "replacing keeps the size"
        );
        assert_eq!(c.insert("d", 4), vec!["c"]);
        assert_eq!(c.len(), 2);
    }
}
