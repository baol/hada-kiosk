# Plan: gaps in dashboard rendering and interaction

hada should show anyone's Home Assistant dashboard on a wall panel and behave
as HA does, without a browser. This file lists what it does not yet do, in
order of priority: first what common dashboards show wrong or cannot use, then
the less common cards and options, then looks and custom cards. Within a
group, the most widely used comes first.

hada opens no windows on a tap, with three exceptions decided for a kiosk:
the option list of a select or a mode dropdown (as HA's dropdowns), the
confirmation prompt (P1.5) and the QR code for links (P3.3). Anything else
that would need one is out of scope (end of this file).

[AGENTS.md](../AGENTS.md) says how to pick up an item and how to update this
file when it is merged.

Status: `todo`, `doing` (a branch or PR is open: name it), `partial` (merged,
with what is left written under it). Done items are removed; git history keeps
them.

## P1: common dashboards show it wrong or cannot use it

### P1.1 Missing tile features — partial
Supported: toggle, cover open/close, position, tilt and tilt position, light
brightness, fan speed (buttons or slider, `style:`), numeric input, target temperature, update actions,
media volume slider, select options, button, the climate hvac / preset / fan /
swing / horizontal swing modes (`style: icons` or `dropdown`, and the list of
modes to show), target humidity, light colour temperature, light colour
(`controls: hue`, `saturation`, `hue_saturation`), light effect and light
colour favourites (from the light's registry entry, else HA's defaults; read
with `config/entity_registry/get_entries` at connect), media playback
(HA's default row or `controls:`, dimmed or `hide_disabled_controls`),
media source, sound mode and volume buttons. Mode lists
reuse `ModeList` and the option list; a new list of modes (fan presets, water
heater, humidifier) is another `ModeList`. Colour sliders use
`GradientSlider`. Missing, in groups; each group is one PR, the first group
first:
1. Fan and cover: `fan-preset-modes`, `fan-direction`, `fan-oscillate`,
   `cover-position-favorite`, `cover-tilt-favorite`
2. Security: `alarm-modes`, `lock-commands`, `lock-open-door` (these need
   P1.5 when the card asks for confirmation)
3. Vacuum and mower: `vacuum-commands`, `vacuum-fan-speed`,
   `lawn-mower-commands`
4. Valve, water heater, humidifier: `valve-open-close`, `valve-position`,
   `valve-position-favorite`, `water-heater-operation-modes`,
   `humidifier-toggle`, `humidifier-modes`
5. Helpers: `timer-actions`, `timer-presets`, `counter-actions`, `date-set`
6. Displays: `trend-graph`, `bar-gauge`, `temperature-forecast`,
   `precipitation-forecast`, `area-controls`

### P1.2 Markdown formatting — todo
The markdown card shows each line as plain text: `#` headings, `**` and
backticks are stripped, and a line that is only `[text](url)` becomes a link.
Everything else shows as written: `*italic*`, lists (`- `, `1. `), links inside
a sentence, `<ha-icon>`, images, tables, `<br>` and blank-line paragraphs.
Templates (rendered by Home Assistant since the `render_template` work) often
produce lists and bold text, so this shows on many cards.
- Headings by level, bold and italic, bullet and numbered lists, inline links,
  paragraphs; `text_only: true` (no card background) and `show_empty: false`
  (no card when the text is empty).
- Images and tables: later, as their own item, if they turn out common.
- Done when: the demo's markdown cards render these in a `--screenshot`, with
  tests of the parsing.

### P1.3 `navigate` actions and subviews — todo
A `navigate` tap, hold or double-tap action is parsed (`ActionSpec::Navigate`)
but never run, so buttons and tiles that switch views do nothing. Subviews
(`subview: true`) are listed in the view bar like any other view, which HA
does not do, and have no back button.
- Run `navigation_path` when it names a view of the shown dashboard
  (`/<dashboard>/<view path>` or `<view path>`, with or without `#anchor`).
- A path to another dashboard: load that dashboard and view, as HA does; back
  returns to the one before.
- Subviews: left out of the view bar. On one, the bar shows its title and a
  back arrow (no icon), as HA does; back goes to `back_path`, or else to the
  previous view.
- Done when: a button with `navigate` opens its view, a subview opens and goes
  back, and a link to another dashboard switches to it, in tests and in the
  app.

### P1.4 `hold_action` and `double_tap_action` — todo
`hold_action` is read into `CardConfig` and then ignored; `double_tap_action`
is not read at all. Both go wherever `tap_action` is used (tile, button,
entities rows, picture cards, badges, heading entities), with HA's defaults
(hold: more-info, double tap: none). more-info is out of scope, so a hold
whose action is more-info does nothing.
- Done when: every place that runs `tap_action` runs the other two as well,
  with tests in `normalise.rs`.

### P1.5 `confirmation` on actions — doing (`confirm-actions`)
An action's `confirmation` (`text`, `exemptions`) is not read, so the action
runs at once. Ask first, made for a kiosk: a modal over the whole panel with
a clear title (the `text`, or "Run <action> on <name>?") and only two big
buttons, Yes and No. Yes is not where the finger was: when the tap was in the
upper half, Yes is in the lower half, and the other way round. A tap outside
the buttons is No. `exemptions` need the logged-in user (P2.2); until then
every user is asked.
- Done when: an action with `confirmation: true` asks first and runs only on
  Yes, in a `--screenshot` test of the modal and in the app.

### P1.6 `tap_action` of tiles and glance items — todo
A tile's `tap_action` is not read: its header toggles by `icon_tap_action` (or
by default, for an entity that can be toggled), and a tile of a script or with
`perform-action` does nothing. Glance items toggle whatever their `tap_action`
says, also when it is `none` or asks for a confirmation.
- A tap on a tile runs its `tap_action`, a tap on its icon the
  `icon_tap_action`, with HA's defaults; more-info does nothing.
- Done when: a script tile with `perform-action` runs, one with a
  `confirmation` asks first, and a glance item follows its `tap_action`, with
  tests.

### P1.7 `visibility` of badges — todo
Cards and sections follow their `visibility` conditions; badges do not read
them, so a badge meant for one state always shows.
- Done when: a view's badges appear and disappear with their conditions, as
  cards do, with tests.

### P1.8 `color` of tiles and badges — todo
Not read: an active tile is always amber, an inactive one or a sensor grey, a
cover's slider purple. HA colours the icon, its circle and the sliders and
buttons of the features with it, by name (`teal`) or as `#rrggbb`.
- Done when: tiles, their features and badges take their `color`, else HA's
  colour for the entity's domain and state, in a `--screenshot`.

### P1.9 Cover buttons wider than their tile — todo
The three buttons of `cover-open-close` do not shrink in a tile of 6 columns:
the last one runs past the tile's edge.
- Done when: they share the tile's width in a `--screenshot` with two such
  tiles side by side.

### P1.10 Icons and names of heading badges — todo
A heading's entity badges read only `entity`: their `icon`, `name`, `color`,
`show_icon`, `show_state` and `visibility` are ignored.

## P2: less common cards and options

### P2.1 Missing built-in cards — todo
Shown as a placeholder today, most used first:
- `alarm-panel` (keypad, arm modes)
- `todo-list` and `shopping-list`
- `statistic` (one number from long-term statistics)
- `logbook`
- `entity-filter` (the entities card, filtered by state)
- `clock`, `date`
- `timer-list`, `alert`, `shortcut`
- `humidifier`, `plant-status`, `distribution`
- `picture-elements` (state icons, labels and actions over an image)
- Header and footer rows of the entities card (`header:`, `footer:`)
- `iframe` and `energy-*` cards: keep the placeholder, with a clearer text.

### P2.2 `user` and `location` visibility conditions — todo
Both count as met (`visibility.rs`), so cards meant for one user show to all.
Ask `auth/current_user` once after login; `location` needs the person or
device tracker of that user. Templates need the same user: Home Assistant's
markdown card passes `user` (the name) as a template variable, so a template
that greets the user renders it empty today.

### P2.3 Dashboards without a stored config — todo
A dashboard that uses a strategy (the auto-generated overview, `strategy:` in
the config) has no views to show. Build a simple one from the area registry:
one view per area, a tile per entity.

### P2.4 `sidebar` views — todo
`type: sidebar` falls back to masonry. Lay it out as a wide main column and a
narrow side column (cards with `view_layout.position: sidebar`), one column
when narrow.

### P2.5 Registry changes while connected — todo
Areas (area cards) and lights' favourite colours are read from the
registries when hada connects. A change made in Home Assistant afterwards
(an entity moved to another area, a favourite colour added) shows only after
the next reconnect. Done: hada follows `entity_registry_updated` (and the
area and device registry events for areas) and reads what changed again.

## P3: looks, custom cards and the rest

### P3.1 Themes — todo
Dashboard and view `theme`, and HA's theme variables that matter here
(primary, accent, card background, text, state colours). Read with
`frontend/get_themes`.

### P3.2 Popular custom cards — todo
The most popular first, by HACS downloads (check the numbers when picking one
up). Likely order: `custom:mushroom-*`, `card_mod` (ignore the styling, keep
the card), `custom:mini-graph-card`, `custom:button-card`,
`custom:mini-media-player`, `custom:bubble-card`, `custom:apexcharts-card`,
`custom:layout-card`, `custom:auto-entities`. Each one is decided with the
maintainer before work starts.

### P3.3 `url` actions — todo
A link cannot be opened on a wall panel. Show a modal with a QR code of the
URL, so a phone can open it, and a close button; a tap outside also closes
it. A relative `url_path` is joined to the Home Assistant address.

### P3.4 `assist` actions — todo
No voice yet: keep it a no-op that logs.

### P3.5 Pictures in badges — todo
`show_entity_picture` of a badge (a person's photo) is not read: the badge
shows the icon.

### P3.6 Weather card as in HA — todo
HA draws coloured condition icons, today's high and low under the temperature
and decimals in the forecast; hada draws outline icons, wind and whole degrees.

### P3.7 Unavailable entities — todo
HA marks a tile of an unavailable entity with an orange exclamation mark; hada
only dims it.

## Out of scope

Not to be picked up; listed so nobody adds them again.

- **more-info dialog.** HA opens a window with the entity's controls and
  history (a sensor's history plot, a light's colour wheel) when a card or row
  is tapped. hada opens no windows on a tap: where more-info is the action
  (often the default), the tap toggles a toggleable entity, runs a script,
  scene or button, and otherwise does nothing.
