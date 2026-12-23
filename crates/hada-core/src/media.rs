//! Media players for the `media-control` card: which controls a player offers,
//! where its artwork is, and how far the track has played.

use crate::model::PlaybackControl;
use crate::state::EntityState;
use crate::timefmt::parse_rfc3339;

/// `MediaPlayerEntityFeature` bits (Home Assistant `media_player/const.py`).
const PAUSE: u32 = 1;
const VOLUME_SET: u32 = 4;
const VOLUME_MUTE: u32 = 8;
const PREVIOUS_TRACK: u32 = 16;
const NEXT_TRACK: u32 = 32;
const TURN_ON: u32 = 128;
const TURN_OFF: u32 = 256;
const PLAY: u32 = 16384;

/// The controls a player supports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MediaFeatures {
    pub play_pause: bool,
    pub previous: bool,
    pub next: bool,
    pub power: bool,
    pub volume: bool,
    pub mute: bool,
}

impl MediaFeatures {
    pub fn from_flags(flags: u32) -> Self {
        let has = |f: u32| flags & f != 0;
        MediaFeatures {
            play_pause: has(PAUSE) || has(PLAY),
            previous: has(PREVIOUS_TRACK),
            next: has(NEXT_TRACK),
            power: has(TURN_ON) || has(TURN_OFF),
            volume: has(VOLUME_SET),
            mute: has(VOLUME_MUTE),
        }
    }

    pub fn of(st: &EntityState) -> Self {
        Self::from_flags(st.attr_u32("supported_features").unwrap_or(0))
    }
}

const VOLUME_STEP: u32 = 1024;
const STOP: u32 = 4096;
const SHUFFLE_SET: u32 = 32768;
const REPEAT_SET: u32 = 262144;

/// A button of the `media-player-playback` row, as HA builds it
/// (`media-player-playback-controls.ts`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackButton {
    pub icon: &'static str,
    /// What a tap does, as resolved now (play/pause follows the state).
    pub action: crate::actions::Action,
    /// Does not apply now (next while off): dimmed.
    pub disabled: bool,
    /// Previous or next track: left out of a narrow tile's long row.
    pub track: bool,
}

/// HA's default row; players with `assumed_state` cannot tell on from off or
/// play from pause, so they get one button each.
const DEFAULT_CONTROLS: [PlaybackControl; 4] = [
    PlaybackControl::Power,
    PlaybackControl::Previous,
    PlaybackControl::PlayPause,
    PlaybackControl::Next,
];
const ASSUMED_CONTROLS: [PlaybackControl; 6] = [
    PlaybackControl::TurnOn,
    PlaybackControl::TurnOff,
    PlaybackControl::Previous,
    PlaybackControl::Play,
    PlaybackControl::Pause,
    PlaybackControl::Next,
];

/// The playback row: the card's controls (or HA's default) the player
/// supports, each disabled when it does not apply now, or left out with
/// `hide_disabled`.
pub fn playback_buttons(
    st: &EntityState,
    controls: Option<&[PlaybackControl]>,
    hide_disabled: bool,
) -> Vec<PlaybackButton> {
    use crate::actions::Action::{self, MediaService};
    use PlaybackControl::*;
    let flags = st.attr_u32("supported_features").unwrap_or(0);
    let has = |f: u32| flags & f != 0;
    let assumed = st.attributes.get("assumed_state") == Some(&serde_json::Value::Bool(true));
    let active = is_powered(st);
    let unavailable = st.state == "unavailable";
    let playing = st.state == "playing";
    let context = playing || st.state == "paused" || assumed;
    let controls = controls.unwrap_or(if assumed {
        &ASSUMED_CONTROLS
    } else {
        &DEFAULT_CONTROLS
    });
    let supported = |c: PlaybackControl| match c {
        TurnOn => has(TURN_ON),
        TurnOff => has(TURN_OFF),
        Power => has(TURN_ON) || has(TURN_OFF),
        Play => has(PLAY),
        Pause => has(PAUSE),
        PlayPause => has(PLAY) || has(PAUSE),
        Stop => has(STOP),
        Previous => has(PREVIOUS_TRACK),
        Next => has(NEXT_TRACK),
        VolumeDown | VolumeUp => has(VOLUME_STEP),
        VolumeMute => has(VOLUME_MUTE),
        Shuffle => has(SHUFFLE_SET),
        Repeat => has(REPEAT_SET),
    };
    let button = |icon, action: Action, disabled| PlaybackButton {
        icon,
        action,
        disabled,
        track: false,
    };
    controls
        .iter()
        .copied()
        .filter(|c| supported(*c))
        .map(|c| match c {
            TurnOn => button(
                "mdi:power-on",
                MediaService("turn_on"),
                unavailable || (active && !assumed),
            ),
            TurnOff => button(
                "mdi:power-off",
                MediaService("turn_off"),
                !active && !assumed,
            ),
            Power => button(
                "mdi:power-standby",
                MediaService(if active { "turn_off" } else { "turn_on" }),
                unavailable || !has(if active { TURN_OFF } else { TURN_ON }),
            ),
            Play => button(
                "mdi:play",
                MediaService("media_play"),
                !assumed && (!active || playing),
            ),
            Pause => button(
                "mdi:pause",
                MediaService("media_pause"),
                !playing && !assumed,
            ),
            PlayPause => {
                let (icon, service) = match (playing, has(PAUSE)) {
                    (false, _) => ("mdi:play", "media_play"),
                    (true, true) => ("mdi:pause", "media_pause"),
                    (true, false) => ("mdi:stop", "media_stop"),
                };
                button(icon, MediaService(service), !active)
            }
            Stop => button("mdi:stop", MediaService("media_stop"), !context),
            Previous => PlaybackButton {
                track: true,
                ..button(
                    "mdi:skip-previous",
                    MediaService("media_previous_track"),
                    !context,
                )
            },
            Next => PlaybackButton {
                track: true,
                ..button("mdi:skip-next", MediaService("media_next_track"), !context)
            },
            VolumeDown => button("mdi:volume-minus", MediaService("volume_down"), !active),
            VolumeUp => button("mdi:volume-plus", MediaService("volume_up"), !active),
            VolumeMute => {
                let muted =
                    st.attributes.get("is_volume_muted") == Some(&serde_json::Value::Bool(true));
                button(
                    if muted {
                        "mdi:volume-off"
                    } else {
                        "mdi:volume-high"
                    },
                    Action::VolumeMute(!muted),
                    !active,
                )
            }
            Shuffle => {
                let on = st.attributes.get("shuffle") == Some(&serde_json::Value::Bool(true));
                button(
                    if on {
                        "mdi:shuffle"
                    } else {
                        "mdi:shuffle-disabled"
                    },
                    Action::Shuffle(!on),
                    !context,
                )
            }
            // off → one → all → off, as in HA.
            Repeat => {
                let (icon, next) = match st.attr_str("repeat").unwrap_or("off") {
                    "all" => ("mdi:repeat", "off"),
                    "one" => ("mdi:repeat-once", "all"),
                    _ => ("mdi:repeat-off", "one"),
                };
                button(icon, Action::Repeat(next), !context)
            }
        })
        .filter(|b| !(hide_disabled && b.disabled))
        .collect()
}

/// Whether the player is on: its controls (volume included) only work then.
pub fn is_powered(st: &EntityState) -> bool {
    !matches!(
        st.state.as_str(),
        "off" | "standby" | "unavailable" | "unknown"
    )
}

/// Position and duration in seconds. While playing, the position moves on from
/// `media_position_updated_at` (as the Home Assistant frontend does).
pub fn progress(st: &EntityState, now: f64) -> Option<(f64, f64)> {
    let duration = st.attr_f64("media_duration").filter(|d| *d > 0.0)?;
    let mut position = st.attr_f64("media_position").unwrap_or(0.0);
    if st.state == "playing" {
        if let Some(at) = st
            .attr_str("media_position_updated_at")
            .and_then(parse_rfc3339)
        {
            position += (now - at).max(0.0);
        }
    }
    Some((position.clamp(0.0, duration), duration))
}

/// "3:07", "1:02:05".
pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Where to download the artwork: Home Assistant's proxy (`entity_picture_local`)
/// when there is one, else `entity_picture`. Relative paths are joined to `base`.
pub fn artwork_url(base: &str, st: &EntityState) -> Option<String> {
    if matches!(st.state.as_str(), "off" | "unavailable" | "unknown") {
        return None;
    }
    let pic = st
        .attr_str("entity_picture_local")
        .or_else(|| st.attr_str("entity_picture"))
        .filter(|p| !p.is_empty())?;
    absolute_url(base, pic)
}

/// A picture card's image for an `image_entity`. An image entity's picture URL
/// (`/api/image_proxy/…?token=…`) stays the same when the image changes; its
/// state (the time of the change) does, so it goes into the URL to fetch again.
pub fn picture_url(base: &str, st: &EntityState) -> Option<String> {
    let url = artwork_url(base, st)?;
    let sep = if url.contains('?') { '&' } else { '?' };
    let state: String = st
        .state
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '.' | '_' => c.to_string(),
            c => format!("%{:02X}", c as u32 & 0xff),
        })
        .collect();
    Some(format!("{url}{sep}_={state}"))
}

/// A camera's still image: its picture URL, changed every `every` seconds so
/// a fresh frame is fetched (the camera's state rarely changes).
pub fn camera_url(base: &str, st: &EntityState, now: f64, every: f64) -> Option<String> {
    let url = artwork_url(base, st)?;
    let sep = if url.contains('?') { '&' } else { '?' };
    Some(format!("{url}{sep}_={}", (now / every).floor() as i64))
}

/// An image address as Home Assistant configs give it: absolute, or a path on
/// Home Assistant (`/local/…`, `/api/image_proxy/…`) joined to `base`.
pub fn absolute_url(base: &str, pic: &str) -> Option<String> {
    if pic.starts_with("http://") || pic.starts_with("https://") {
        Some(pic.to_string())
    } else if pic.starts_with('/') {
        Some(format!("{}{pic}", base.trim_end_matches('/')))
    } else {
        None
    }
}

/// "Artist · Album" (either may be missing).
pub fn subtitle(st: &EntityState) -> String {
    [st.attr_str("media_artist"), st.attr_str("media_album_name")]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every playback feature HA has bits for.
    const ALL: u32 = PAUSE
        | PLAY
        | STOP
        | PREVIOUS_TRACK
        | NEXT_TRACK
        | TURN_ON
        | TURN_OFF
        | VOLUME_STEP
        | VOLUME_MUTE
        | SHUFFLE_SET
        | REPEAT_SET;

    fn player(state: &str, flags: u32) -> EntityState {
        EntityState::new(state).with_attr("supported_features", json!(flags))
    }

    fn summary(b: &[PlaybackButton]) -> Vec<(&'static str, bool)> {
        b.iter().map(|b| (b.icon, b.disabled)).collect()
    }

    #[test]
    fn default_row_follows_the_state() {
        use crate::actions::Action::MediaService;
        let playing = playback_buttons(&player("playing", ALL), None, false);
        assert_eq!(
            summary(&playing),
            [
                ("mdi:power-standby", false),
                ("mdi:skip-previous", false),
                ("mdi:pause", false),
                ("mdi:skip-next", false)
            ]
        );
        assert_eq!(playing[0].action, MediaService("turn_off"));
        assert_eq!(playing[2].action, MediaService("media_pause"));
        assert!(playing[1].track && playing[3].track && !playing[2].track);
        // Off: power turns on; play/pause and the track buttons are dimmed.
        let off = playback_buttons(&player("off", ALL), None, false);
        assert_eq!(off[0].action, MediaService("turn_on"));
        assert_eq!(
            off.iter().map(|b| b.disabled).collect::<Vec<_>>(),
            [false, true, true, true]
        );
        // hide_disabled_controls: only power is left.
        assert_eq!(playback_buttons(&player("off", ALL), None, true).len(), 1);
        // Playing, but it cannot pause: stop.
        let no_pause = playback_buttons(&player("playing", ALL & !PAUSE), None, false);
        assert_eq!(no_pause[2].action, MediaService("media_stop"));
        // Only what the player supports.
        let few = playback_buttons(&player("playing", PLAY | PAUSE), None, false);
        assert_eq!(summary(&few), [("mdi:pause", false)]);
        // assumed_state: separate on, off, play and pause.
        let assumed = player("off", ALL).with_attr("assumed_state", json!(true));
        let row = playback_buttons(&assumed, None, false);
        assert_eq!(row.len(), 6);
        assert!(
            row.iter().all(|b| !b.disabled),
            "an assumed player can do all"
        );
    }

    #[test]
    fn card_controls_toggle_as_ha() {
        use crate::actions::Action;
        use PlaybackControl::*;
        let st = player("paused", ALL)
            .with_attr("shuffle", json!(true))
            .with_attr("repeat", json!("one"))
            .with_attr("is_volume_muted", json!(false));
        let row = playback_buttons(
            &st,
            Some(&[Shuffle, Repeat, VolumeMute, VolumeUp, Stop, Play, Pause]),
            false,
        );
        assert_eq!(row[0].action, Action::Shuffle(false));
        assert_eq!(row[0].icon, "mdi:shuffle");
        assert_eq!(
            (row[1].icon, &row[1].action),
            ("mdi:repeat-once", &Action::Repeat("all"))
        );
        assert_eq!(row[2].action, Action::VolumeMute(true));
        assert_eq!(row[3].action, Action::MediaService("volume_up"));
        assert!(!row[4].disabled, "stop applies while paused");
        assert!(
            !row[5].disabled && row[6].disabled,
            "paused: play, not pause"
        );
        let all = player("playing", ALL).with_attr("repeat", json!("all"));
        let row = playback_buttons(&all, Some(&[Repeat]), false);
        assert_eq!(row[0].action, Action::Repeat("off"));
    }

    #[test]
    fn features() {
        let f = MediaFeatures::from_flags(1 | 4 | 8 | 16 | 32 | 128 | 256 | 16384);
        assert!(f.play_pause && f.previous && f.next && f.power && f.volume && f.mute);
        let tv = MediaFeatures::from_flags(128 | 256);
        assert_eq!(
            tv,
            MediaFeatures {
                power: true,
                ..Default::default()
            }
        );
        assert!(MediaFeatures::from_flags(16384).play_pause);
    }

    #[test]
    fn progress_moves_while_playing() {
        let st = EntityState::new("playing")
            .with_attr("media_duration", json!(200))
            .with_attr("media_position", json!(60))
            .with_attr(
                "media_position_updated_at",
                json!("1970-01-01T00:01:40+00:00"),
            );
        assert_eq!(progress(&st, 110.0), Some((70.0, 200.0)));
        assert_eq!(progress(&st, 10_000.0), Some((200.0, 200.0)), "clamped");
        let paused = EntityState {
            state: "paused".into(),
            ..st.clone()
        };
        assert_eq!(progress(&paused, 110.0), Some((60.0, 200.0)));
        assert_eq!(progress(&EntityState::new("playing"), 0.0), None);
        assert_eq!(fmt_time(187.9), "3:07");
        assert_eq!(fmt_time(3725.0), "1:02:05");
    }

    #[test]
    fn picture_urls_follow_the_state() {
        let base = "http://ha.local:8123";
        let st = EntityState::new("2026-12-05T17:41:00.5+00:00").with_attr(
            "entity_picture",
            json!("/api/image_proxy/image.art?token=abc"),
        );
        assert_eq!(
            picture_url(base, &st).as_deref(),
            Some("http://ha.local:8123/api/image_proxy/image.art?token=abc&_=2026-12-05T17%3A41%3A00.5%2B00%3A00")
        );
        let plain = EntityState::new("home").with_attr("entity_picture", json!("/local/me.jpg"));
        assert_eq!(
            picture_url(base, &plain).as_deref(),
            Some("http://ha.local:8123/local/me.jpg?_=home")
        );
    }

    #[test]
    fn artwork_urls() {
        let base = "http://ha.local:8123/";
        let proxy = "/api/media_player_proxy/media_player.m?token=t&cache=c";
        let st = EntityState::new("playing")
            .with_attr("entity_picture", json!("https://i.example.com/cover.jpg"))
            .with_attr("entity_picture_local", json!(proxy));
        assert_eq!(
            artwork_url(base, &st).as_deref(),
            Some("http://ha.local:8123/api/media_player_proxy/media_player.m?token=t&cache=c")
        );
        let remote = EntityState::new("paused")
            .with_attr("entity_picture", json!("https://i.example.com/cover.jpg"));
        assert_eq!(
            artwork_url(base, &remote).as_deref(),
            Some("https://i.example.com/cover.jpg")
        );
        let off = EntityState {
            state: "off".into(),
            ..st.clone()
        };
        assert_eq!(artwork_url(base, &off), None);
        assert_eq!(artwork_url(base, &EntityState::new("idle")), None);
        let full = EntityState::new("playing")
            .with_attr("media_artist", json!("Artist"))
            .with_attr("media_album_name", json!("Album"));
        assert_eq!(subtitle(&full), "Artist · Album");
        assert_eq!(subtitle(&EntityState::new("playing")), "");
    }
}
