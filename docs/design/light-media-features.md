# Light and media tile features (P1.1 groups 1 and 2)

Status: agreed. PR 1 (light colour temperature, colour, effect) is merged; PRs 2 and 3 are to do.

## Why

After brightness, the light and media-player features are the tile features
people use most. Today a tile that has them shows nothing where they should
be, so on a panel the light's colour can't be changed and the player can't be
started or paused. This proposal follows what Home Assistant's frontend does
(read from its source, `src/panels/lovelace/card-features/`), so a dashboard
works the same in hada as in the browser.

![Mockup](light-media-mock.png)

The mockup uses hada's theme colours and tile sizes. It is a drawing, not a
hada screenshot: the real screenshots come with each PR.

## What HA does, and what hada will do

### Group 1: light

| Feature | Shown when (HA) | Control | Service |
|---|---|---|---|
| `light-color-temp` | `supported_color_modes` has `color_temp` | slider from `min_color_temp_kelvin` to `max_color_temp_kelvin` (defaults 2000–6500), warm-to-cool gradient track, value in K | `light.turn_on color_temp_kelvin` |
| `light-color` | a colour mode (`hs`, `xy`, `rgb`, `rgbw`, `rgbww`) | `controls: hue` (default), `saturation` or `hue_saturation`. With both: one big slider and a small square beside it that swaps the two | `light.turn_on hs_color`. Moving the hue keeps the saturation when the light is in a colour mode, else uses 100 |
| `light-color-favorites` | colour or colour-temperature support | as many colour pills as fit (at least 32 px each), in the favourites' order | `light.turn_on` with that favourite (`color_temp_kelvin`, `hs_color`, `rgb_color`, …) |
| `light-effect` | `supported_features & 4` and `effect_list` not empty | the dropdown from the climate work: "Effect: Colorloop", then the option list. `effects:` filters and orders the list | `light.turn_on effect` |

Favourites: HA reads them from the light's entity registry entry
(`options.light.favorite_colors`). When there are none, it builds defaults:
4 colour temperatures across the light's range (or across 2000–6500 K as RGB
for colour-only lights), then 4 fixed colours for colour lights (blue
`#7FACFF`, purple `#D796FF`, …). hada will do the same. Reading the registry
entry is a new websocket call (`config/entity_registry/get`, one per light
that has this feature, sent once at startup and again after reconnecting).

### Group 2: media player

| Feature | Shown when (HA) | Control | Service |
|---|---|---|---|
| `media-player-playback` | any media player | a row of buttons. Default: power, previous, play/pause, next (players with `assumed_state`: on, off, previous, play, pause, next). With `controls:` any of `turn_on`, `turn_off`, `media_play`, `media_pause`, `media_play_pause`, `media_stop`, `media_previous_track`, `media_next_track`, `volume_down`, `volume_up`, `volume_mute`, `shuffle`, `repeat` | the matching `media_player.*` service. Mute, shuffle and repeat toggle (repeat cycles off → one → all) |
| `media-player-source` | `supported_features` has SELECT_SOURCE | dropdown "Source: Radio" → option list. `sources:` filters and orders it | `media_player.select_source` |
| `media-player-sound-mode` | SELECT_SOUND_MODE and `sound_mode_list` not empty | dropdown "Sound mode: Music" → option list. `sound_modes:` filters and orders it | `media_player.select_sound_mode` |
| `media-player-volume-buttons` | VOLUME_SET | − value + (step `step`, default 5 %), then a mute button unless `show_mute_button: false` | `volume_set`, `volume_mute` |

Details of the playback row that HA has and hada will copy:
- A control is left out when the player does not support it.
- A control that does not apply right now (next while the player is off) is
  drawn dimmed, or left out with `hide_disabled_controls: true`.
- Play/pause and power each show one button that follows the state: pause
  while playing (stop if the player cannot pause), play otherwise.
- In a tile narrower than 200 px, previous and next are dropped when there are
  more than 3 buttons.

## How it fits hada

- **Dropdowns** (effect, source, sound mode) are three more `ModeList`s
  (`Effect`, `Source`, `SoundMode`). The option list, its title and the
  `set-mode` callback are reused unchanged from the climate work.
- **Button rows** (playback, volume) reuse the `mode-buttons` row and
  `IconButton` with `selected`. A new `enabled: false` state gives the dimmed
  look.
- **Colour temperature and colour** need one new widget: a slider whose track
  is a gradient with a white thumb, as in HA (the fill slider would hide the
  gradient). Colour temperature, hue and saturation all use it. Slint draws
  linear gradients in the software renderer. A 40 px radius on a 40 px-high
  track stays inside the 16-bit clip limit.
- **Attributes**: the state store does not keep any of these yet:
  `color_temp_kelvin`, `min_color_temp_kelvin`, `max_color_temp_kelvin`,
  `supported_color_modes`, `hs_color`, `rgb_color`, `effect`, `effect_list`,
  `sound_mode`, `sound_mode_list`, `shuffle`, `repeat`. Each PR adds the ones
  it needs to `KEPT_ATTRIBUTES` (the climate features were blank until their
  attributes were added there).
- **Narrow tiles**: the 200 px rule is a Slint condition on the row's width,
  not something worked out in Rust.

## PRs

1. **Light: colour temperature, colour, effect.** Adds the gradient slider and
   the `Effect` list.
2. **Light: favourites.** Split off because it adds the entity-registry call
   and its reconnect handling. Without the registry entry it still shows HA's
   defaults.
3. **Media: playback, source, sound mode, volume buttons.**

The plan (`docs/PLAN.md`) is updated in each PR. This file goes once the last
of the three is merged.

## Test plan

Each PR runs the same checks.

**Unit tests (hada-core)**
- Parsing: each feature type with and without its options (`controls`,
  `effects`, `sources`, `sound_modes`, `step`, `show_mute_button`,
  `hide_disabled_controls`), and the defaults.
- When it is shown: a table of entity states (colour modes, supported features,
  empty lists, `unavailable`) mapped to shown or not, mirroring HA's
  `supports…FromState` functions.
- Service calls: every control and the data it sends (kelvin rounding,
  `hs_color` keeping saturation, `volume_level` 0–1 clamped, repeat cycling,
  mute toggling).
- Favourites: the defaults for a colour-temperature light, a colour-only
  light and a light that has both. Registry favourites win over the defaults.
- `KEPT_ATTRIBUTES` keeps every new attribute (as the climate test does).

**Unit tests (hada UI data)**
- `fill_feature`: button order, enabled and dimmed buttons, the playback
  button following the state (play ↔ pause ↔ stop), dropdown labels
  ("Source: Radio"), slider ranges and values.

**Integration**
- `mock_ha`: one service call from each new kind of control goes over the
  websocket with the right domain, service and data. For PR 2, the
  `config/entity_registry/get` request and its answer, including after a
  reconnect.

**Screenshots (`--screenshot`)**
- The demo dashboard gets a "Light & media" section: a colour light with all
  four light features, a light with colour temperature only (to check that
  colour and effect are not shown), a playing player with every media
  feature, and an off player in a narrow tile.
- Renders: landscape and portrait, the option lists open (`--open-select
  light.x:effect`, `media_player.x:source`), and a scrolled one.
- The committed screenshots must not change unless the PR means them to.

**On a device**
- On Android and on a Linux panel build, with a real light and a real
  player: the colour changes, play/pause works and the source switches. Both
  render more slowly than a desktop, so this also checks that dragging the
  gradient slider stays smooth.

## Decisions

1. Colour temperature, hue and saturation use HA's look: a gradient track
   with a white thumb.
2. Playback buttons that don't apply right now are dimmed, as in HA, and
   hidden only with `hide_disabled_controls: true`.
