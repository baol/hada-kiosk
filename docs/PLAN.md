# Plan: gaps in dashboard rendering and interaction

hada should show anyone's Home Assistant dashboard on a wall panel and behave
as HA does, without a browser. This file lists what it does not yet do, in
order of priority: first what common dashboards show wrong or cannot use, then
the less common cards and options, then looks and custom cards. Within a
group, the most widely used comes first.

hada opens no windows on a tap, with three exceptions decided for a kiosk:
the option list of a select or a mode dropdown (as HA's dropdowns), the
confirmation prompt and the QR code for links (P3.3). Anything else
that would need one is out of scope (end of this file).

[AGENTS.md](../AGENTS.md) says how to pick up an item and how to update this
file when it is merged.

Status: `todo`, `doing` (a branch or PR is open: name it), `partial` (merged,
with what is left written under it). Done items are removed; git history keeps
them.

## P1: common dashboards show it wrong or cannot use it

### P1.1 `navigate` to another dashboard — partial
`navigate` opens the views of the dashboard shown, and subviews have their way
back. A `navigation_path` to another dashboard does nothing.
- Load that dashboard and view, as HA does; back returns to the one before.
- Done when: a link to another dashboard switches to it and back, in tests and
  in the app.

## P2: less common cards and options

### P2.1 Missing built-in cards — partial
Shown as a placeholder today, most used first:
- `alarm-panel` (keypad, arm modes)
- `todo-list` and `shopping-list`
- `statistic` (one number from long-term statistics)
- `logbook`
- `entity-filter` (the entities card, filtered by state)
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
that greets the user renders it empty today. A `confirmation` with
`exemptions` asks everyone until the user is known.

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

### P2.6 Stacks in a panel view — todo
A vertical stack in a `type: panel` view can be as narrow as its content (a
tile above a glance card) instead of filling the view as in HA.

### P2.7 Taps and buttons beside a heading — todo
A heading's entity badges ignore their `tap_action`, and its badges of
`type: button` are not shown.
- Done when: a badge runs its `tap_action` (none by default) and a button shows
  its icon, text and colour and runs its action, with tests.

### P2.8 Codes for locks and alarms — question for the maintainer
A lock or alarm that needs a code works only if it has a default code in Home
Assistant; otherwise its buttons are dimmed. HA asks for the code in a dialog.
- To decide: a keypad over the dashboard would be a fourth popup. The keypad of
  the `alarm-panel` card (P2.1) needs none, but covers alarms only.

### P2.9 Timers count down — todo
A timer shows its state ("Active"); HA shows the time that is left, counting
down each second, in tiles, badges, entities and glance cards.
- Done when: a running timer shows the time to `finishes_at`, a paused one its
  `remaining`, without redrawing more than the text.

### P2.10 `date-set` tile feature — question for the maintainer
A button that sets the date of an `input_datetime`, `date` or `datetime`. HA
opens a calendar.
- To decide: a calendar would be a fourth popup.

### P2.11 Area card options — todo
Beside its picture and buttons HA's area card has `display_type` (`compact`,
`icon`, `picture`, `camera`), `color`, `sensor_classes`, `alert_classes`,
`exclude_entities` (hada: for the `area-controls` buttons only), a tap action
or `navigation_path`, and `aspect_ratio`. Without `area-controls` HA shows no
buttons; hada shows one per light, switch and fan.
- To decide in the PR: whether to follow HA there.

### P2.12 More of markdown — todo
Shown as plain text today: tables (their cells one after another), images (the
alt text), `<ha-alert>` (no coloured box), `<ha-qr-code>` and `<font color>`.
An `<ha-icon>` is drawn only at the start of a line. Links are coloured but do
nothing (P3.3).

### P2.13 12 or 24 hours from the user's profile — todo
hada writes times with 24 hours everywhere; only a clock card's own
`time_format` changes that. HA follows the time format of the user's profile.
- Done when: clocks, calendars, forecasts and graphs follow the profile.

### P2.14 Names made of parts — todo

A `name` may be a list of parts (`entity`, `device`, `area`, `floor`, text).
Lists of texts are shown; with any other part hada shows the entity's own name.
Done when each part is filled from the registries, as HA does.

### P2.15 Say which options are ignored — todo

An option hada does not know is dropped without a word, so a card can look
wrong with nothing to tell why.
- Done when: loading a dashboard logs one line per card that has such options,
  naming the card's type, its title and the options, once per edit of the
  dashboard; options that change nothing on a kiosk (hold and double-tap
  actions, for example) are not listed.

### P2.16 More of `statistics-graph` — todo

Ignored today: `chart_type: line-stack` (drawn as plain lines), all but the
first of `stat_types`, an entity's `color`, `min_y_axis`, `max_y_axis`,
`fit_y_data`, `logarithmic_scale`, `hide_legend` and `unit`.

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
- **`hold_action` and `double_tap_action`.** Nothing on a wall screen shows that
  it can be held or tapped twice, and HA's default for a hold is more-info. A
  tap is the only gesture that runs something.
