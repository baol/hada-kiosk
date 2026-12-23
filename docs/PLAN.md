# Plan: gaps in dashboard rendering and interaction

What hada does not yet do with a Lovelace dashboard, compared with Home
Assistant's own frontend, in order of priority. A gap that makes a common
dashboard misbehave (a tap that does nothing, a card shown as a placeholder)
comes before one that only looks different.

[AGENTS.md](../AGENTS.md) says how to pick up an item and how to update this
file when it is merged.

Status: `todo`, `doing` (a branch or PR is open: name it), `partial` (merged,
with what is left written under it). Done items are removed; git history keeps
them.

## P1: interactions that do nothing

### P1.1 `navigate` actions and subviews — todo
A `navigate` tap, hold or double-tap action is parsed (`ActionSpec::Navigate`)
but never run, so buttons and tiles that switch views do nothing. Subviews
(`subview: true`) have no way in and no back button.
- Run `navigation_path` when it names a view of the current dashboard
  (`/<dashboard>/<view path>` or `<view path>`, with or without `#anchor`).
- Subviews: left out of the view bar, shown with a back arrow that goes to
  `back_path` or the previous view.
- A path to another dashboard: log it and do nothing (for now).
- Done when: a button with `navigate` opens its view, and a subview opens and
  goes back, in a `--screenshot` test and in the app.

### P1.2 `hold_action` and `double_tap_action` — todo
`hold_action` is read into `CardConfig` and then ignored; `double_tap_action`
is not read at all. Both go wherever `tap_action` is used (tile, button,
entities rows, picture cards, badges, heading entities), with HA's defaults
(hold: more-info, double tap: none).
- Done when: every place that runs `tap_action` runs the other two as well, with
  tests in `normalise.rs`.

### P1.3 more-info dialog — todo
`more-info` is HA's default tap for most cards and rows. hada has no dialog,
so these taps toggle or do nothing (see `badge_tap`, `PictureCard`). A native
sheet per domain, in steps:
1. Shell: name, state, last changed, the main control, close on tap outside.
2. Domain controls: light (brightness, colour temperature), cover (position),
   climate (target, modes), fan (speed), media player (transport, volume),
   select / number.
3. History: the 24 h graph `graph.rs` already draws.
- Done when step 1 is in. Steps 2 and 3 stay here as `partial`.

### P1.4 `confirmation` on actions — todo
An action's `confirmation` (`text`, `exemptions`) runs it at once. Ask first
with a small dialog. Before P1.3, so the dialog code is shared.

## P2: cards and options that render wrong or as placeholders

### P2.1 Templates in markdown cards — todo
`markdown` content is shown as written, so `{{ states('sensor.x') }}` shows as
text. Subscribe with `render_template` (websocket) per card, with the card's
`entity_id` hints, and redraw on each result.

### P2.2 Missing tile features — todo
Supported: toggle, cover open/close, position, tilt and tilt position, light
brightness, fan speed, numeric input, target temperature, update actions,
media volume slider, select options, button. Missing, most used first:
- `climate-hvac-modes`, `climate-preset-modes`, `climate-fan-modes`,
  `climate-swing-modes`, `target-humidity`
- `light-color-temp`
- `fan-preset-modes`, `fan-direction`, `fan-oscillate`
- `alarm-modes`, `lock-commands`, `lock-open-door`
- `vacuum-commands`, `lawn-mower-commands`
- `valve-open-close`, `valve-position`
- `water-heater-operation-modes`, `humidifier-toggle`, `humidifier-modes`
- `counter-actions`, `media-player-playback`, `area-controls`, `bar-gauge`
Pick them in groups by domain; each group is one PR.

### P2.3 Missing built-in cards — todo
Shown as a placeholder today, most used first:
- `alarm-panel` (keypad, arm modes)
- `todo-list` and `shopping-list`
- `statistic` (one number from long-term statistics)
- `logbook`
- `entity-filter` (the entities card, filtered by state)
- `clock`
- `humidifier`, `plant-status`
- `picture-elements` (state icons, labels and actions over an image)
- `iframe` and `energy-*` cards: keep the placeholder, with a clearer text.

### P2.4 `user` and `location` visibility conditions — todo
Both count as met (`visibility.rs`), so cards meant for one user show to all.
Ask `auth/current_user` once after login; `location` needs the person or
device tracker of that user.

### P2.5 Dashboards without a stored config — todo
A dashboard that uses a strategy (the auto-generated overview, `strategy:` in
the config) has no views to show. Build a simple one from the area registry
(`areas.json` in screenshots): one view per area, a tile per entity.

### P2.6 `sidebar` views — todo
`type: sidebar` falls back to masonry. Lay it out as a wide main column and a
narrow side column (cards with `view_layout.position: sidebar`), one column
when narrow.

## P3: looks and the rest

### P3.1 Themes — todo
Dashboard and view `theme`, and HA's theme variables that matter here
(primary, accent, card background, text, state colours). Read with
`frontend/get_themes`.

### P3.2 Popular custom cards — todo
Each one decided on its own, after asking: `custom:mushroom-*`,
`custom:button-card`, `card_mod` (ignore, but keep the card).

### P3.3 `url` and `assist` actions — todo
`url`: open the system browser on desktop and Android, nothing on kiosk.
`assist`: no voice yet; keep it a no-op that logs.
