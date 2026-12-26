# Cover wall search: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Find an album or playlist on the cover wall in a few taps, with a
search box and a letter pad drawn inside the card.

**Architecture:** All search logic is a plain Rust type, `WallSearch`, in
`hada-core`: it holds the text and maps positions on screen to items. `App`
owns one per wall, fills the Slint models from it and runs the reset timer.
Slint only draws the box and keys and reports taps.

**Tech stack:** Rust, Slint 1.18. No new dependency.

**Spec:** [cover-wall-search.md](cover-wall-search.md), with its
[mockup](cover-wall-search-mock.png)

## Global constraints

- The box shows unless the card says `filter: false`, and never on an empty wall.
- Matches the name **or** the artist, from the start of a word, running on into
  the next words. Case, accents and punctuation are ignored.
- Keys: 48 px high, 6 px apart; 13, 9 or 7 to a row, whichever is the most that
  leaves keys at least 48 px wide; otherwise 6.
- The search resets after 60 seconds without a tap on the pad or a scroll.
- The pad is part of the card: no window, no popup.
- No `border-radius` on anything that can grow past about 20000 px (AGENTS.md).
- Work on a branch, `feat/cover-wall-search`. Push only when the maintainer asks.

CI runs these; each task ends with all three passing:

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets --features screenshot -- -D warnings && cargo test --workspace --features screenshot
```

## Review focus

1. A decomposed accent (`e` + U+0301) must not split a word: `BJORK` finds
   "Bjo\u{308}rk". Task 1.
2. A state change elsewhere can rebuild the whole dashboard (a conditional card
   appears), often just after playing an album. The search must survive. Task 3.
3. The list changes while a search is on: a tap must play the cover that is
   shown. Task 3.
4. Two walls on one view (albums and playlists): typing in one must not filter
   the other. Task 3.
5. A library with only non-Latin names: every key is dimmed, nothing panics.
   Task 1.

## Files

| File | Change |
|---|---|
| `crates/hada-core/src/wall_search.rs` | new: `WallSearch` and its tests |
| `crates/hada-core/src/lib.rs` | `pub mod wall_search;` |
| `crates/hada-core/src/model.rs`, `normalise.rs` | `CoverWall.filter` |
| `crates/hada/ui/types.slint` | `WallKey`, `WallSearchAction`, `LeafCard` fields |
| `crates/hada/ui/cards/cards.slint` | callback, search box, letter pad |
| `crates/hada/ui/app.slint` | export the new types |
| `crates/hada/src/build_ui.rs`, `app.rs` | search per wall, shown list, timer |
| `crates/hada/src/main.rs`, `scripts/screenshots.sh` | `--wall-search` |
| `README.md`, `docs/PLAN.md` | say what is supported; plan item |

---

### Task 1: Search logic

**Files:** create `crates/hada-core/src/wall_search.rs`; modify `lib.rs`; tests
in the new file.

**Interfaces, produces:**

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key { pub label: char, pub enabled: bool }

#[derive(Debug, Clone, Default)]
pub struct WallSearch { /* private */ }

impl WallSearch {
    /// Index the items again and apply the current text; text that no longer
    /// matches anything is cleared (the pad stays as it was).
    pub fn set_items(&mut self, items: &[WallItem]);
    pub fn open(&mut self);
    /// Clear the text and close the pad.
    pub fn close(&mut self);
    /// Add a character; false (and no change) if it would match nothing.
    pub fn push(&mut self, c: char) -> bool;
    /// Remove the last character, if any.
    pub fn erase(&mut self);
    /// Take over text and open state from before a rebuild; call before `set_items`.
    pub fn resume(&mut self, text: &str, open: bool);
    pub fn is_open(&self) -> bool;
    pub fn text(&self) -> &str;
    /// Indexes into the items, in their order: position on screen → item.
    pub fn shown(&self) -> &[usize];
    /// A to Z, then 0 to 9 if any name or artist has a digit.
    pub fn keys(&self) -> Vec<Key>;
}
```

- [ ] **Step 1: Create the branch and claim the item**

`git switch -c feat/cover-wall-search`. In `docs/PLAN.md`, add at the end of
"P3" the item `### P3.5 Cover wall search — doing (feat/cover-wall-search)`
with one line pointing to the design. Commit it with the three files in
`docs/design/`: "Plan: cover wall search is being worked on; design".

- [ ] **Step 2: Write the failing tests**

Helper `items(&[(&str, &str)]) -> Vec<WallItem>` (name, artist) and
`found(items, text) -> Vec<usize>`, which pushes every character and asserts
that each `push` returns true.

```rust
#[test]
fn finds_title_or_artist() {
    let it = items(&[("Beach Days", "Coastal Static"), ("Abbey Road", "The Beatles"), ("Low Boats", "Orla Finch")]);
    assert_eq!(found(&it, "BEA"), [0, 1]);   // one by title, one by artist
    assert_eq!(found(&it, "ROAD"), [1]);     // title only
    assert_eq!(found(&it, "ORLA"), [2]);     // artist only
    assert_eq!(found(&it, "THEB"), [1]);     // on into the next word
}

#[test]
fn a_match_starts_a_word() {
    let mut s = WallSearch::default();
    s.set_items(&items(&[("Beatles", "")]));
    assert!(!s.push('E'), "E is only inside a word");
    assert_eq!((s.text(), s.shown()), ("", &[0][..]));
}

#[test]
fn a_match_does_not_run_from_title_into_artist() {
    let mut s = WallSearch::default();
    s.set_items(&items(&[("Blue", "Joni")]));
    for c in "BLUE".chars() { assert!(s.push(c)); }
    assert!(!s.push('J'));
}

#[test]
fn accents_and_punctuation() {
    let it = items(&[("Élan", ""), ("Don't", ""), ("Bjo\u{308}rk", ""), ("Straße Ørsted Æon Łódź", ""), ("Jay-Z", ""), ("(Deluxe)", "")]);
    for (text, i) in [("ELAN", 0), ("DONT", 1), ("BJORK", 2), ("STRASSE", 3), ("ORSTED", 3), ("AEON", 3), ("LODZ", 3), ("JAYZ", 4), ("Z", 4), ("DEL", 5)] {
        assert_eq!(found(&it, text), [i], "{text}");
    }
}

#[test]
fn keys_show_what_can_follow() {
    let mut s = WallSearch::default();
    s.set_items(&items(&[("Silver", ""), ("Signals", "")]));
    assert_eq!(s.keys().len(), 26, "no digits on this wall");
    s.push('S'); s.push('I');
    let on: String = s.keys().iter().filter(|k| k.enabled).map(|k| k.label).collect();
    assert_eq!(on, "GL");
    s.set_items(&items(&[("1989", "")]));
    assert_eq!(s.keys().len(), 36);
}

#[test]
fn non_latin_names_disable_every_key() {
    let mut s = WallSearch::default();
    s.set_items(&items(&[("東京", "Кино")]));
    assert!(s.keys().iter().all(|k| !k.enabled));
    assert_eq!(s.shown(), [0]);
}

#[test]
fn clearing_and_new_items() {
    let mut s = WallSearch::default();
    s.set_items(&items(&[("Alpha", ""), ("Beta", "")]));
    s.open(); s.push('B');
    s.set_items(&items(&[("Alpha", ""), ("Gamma", ""), ("Bravo", "")]));
    assert_eq!((s.text(), s.shown()), ("B", &[2][..]));
    s.set_items(&items(&[("Alpha", "")]));
    assert_eq!((s.text(), s.shown(), s.is_open()), ("", &[0][..], true));
    s.push('A'); s.erase(); s.erase();
    assert_eq!((s.text(), s.is_open()), ("", true));
    s.push('A'); s.close();
    assert_eq!((s.text(), s.shown().len(), s.is_open()), ("", 1, false));
    s.resume("AL", true); s.set_items(&items(&[("Alpha", ""), ("Beta", "")]));
    assert_eq!((s.text(), s.shown(), s.is_open()), ("AL", &[0][..], true));
}
```

- [ ] **Step 3: Run them:** `cargo test -p hada-core wall_search`. Expected: does not compile.

- [ ] **Step 4: Implement**

For each item keep, per field (name, artist), one folded string of `A-Z0-9`
and the offsets where words start. A text matches when it is a prefix of the
folded string from any offset. The keys enabled are the characters that follow
the text at those matches. Folding, per character:
- ASCII letters to upper case, digits as they are.
- Accented Latin letters (U+00C0–U+017F) through a `match` table to their base
  letters; ß → SS, Ø → O, Æ → AE, Œ → OE, Ł → L, Þ → TH, Ð and Đ → D.
- Apostrophes (`'`, `’`, `ʼ`) and combining marks (U+0300–U+036F): dropped, and
  the word goes on.
- Other letters (`char::is_alphabetic`): dropped, and the word goes on.
- Anything else ends the word.

- [ ] **Step 5: Run them again.** Expected: PASS. Then the three CI commands.
- [ ] **Step 6: Commit:** "Cover wall: search logic for a keyboard-less pad"

---

### Task 2: Read the `filter` option

**Files:** modify `crates/hada-core/src/model.rs` (`CoverWall`) and
`normalise.rs`; test `cover_wall_card` in `normalise.rs`.

**Interfaces, produces:** `CardKind::CoverWall { …, filter: bool }`.

- [ ] **Step 1: Change the test.** In `cover_wall_card`, expect `filter: true`
  for the first wall and `filter: false` for the YAML one. Add a third wall with
  only `type` and `entity`, and expect `filter: true`.
- [ ] **Step 2: Run** `cargo test -p hada-core cover_wall_card`. Expected: does not compile.
- [ ] **Step 3: Implement.** Read it as `names` is read (`unwrap_or(true)`). The
  comment above keeps only its `max_height` half. In `build_ui.rs`, match the
  new field with `filter: _` for now.
- [ ] **Step 4: Run it again,** expected PASS, then the three CI commands.
- [ ] **Step 5: Commit:** "Cover wall: read the `filter` option"

---

### Task 3: Filter the wall in the app

**Files:** modify `types.slint`, `cards.slint` (the callback only),
`app.slint` (exports), `build_ui.rs`, `app.rs`; tests in `app.rs`.

**Interfaces:**
- Consumes: `WallSearch` (Task 1), `CoverWall.filter` (Task 2).
- Produces, in Slint:

```slint
export struct WallKey { label: string, enabled: bool }
export enum WallSearchAction { open, key, erase, close }
// LeafCard:
    can-search: bool,       // cover wall: show the search box
    search-open: bool,
    search-text: string,
    search-keys: [WallKey],
// Actions; `key` is the character for WallSearchAction.key, else "":
    callback wall-search(card-id: int, what: WallSearchAction, key: string);
```

- Produces, in Rust: `WallCard { …, filter: bool, search: WallSearch }`,
  `App::wall_search(&mut self, card_id: i32, what: WallSearchAction, key: &str)`,
  `App::reset_wall_searches(&mut self)`,
  `const WALL_SEARCH_RESET: Duration = Duration::from_secs(60)`.

- [ ] **Step 1: Write the failing test**

One `#[cfg(all(test, feature = "screenshot"))]` module in `app.rs`. Its helper
calls `headless::install(1024, 600)`, creates `AppWindow`, and calls
`App::install` with a real `unbounded_channel` sender. It then sets a dashboard
with two walls (`sensor.a`, `sensor.p`, topics `a` and `p`) and a
`conditional` card shown when `input_boolean.x` is `on`. States go in as
`HaEvent::Entities`, as `main.rs` does. Test tiles by name from
`built.walls[n].tiles`. Drain the channel to read `CallService` and
`FetchCover`.

Items of `sensor.a`: `a1` "Alpha", `a2` "Beta", `a3` "Bravo"; covers
`https://x/a1.jpg` and so on. `sensor.p`: `p1` "Party", `p2` "Beach".

```rust
#[test] fn a_filtered_wall_plays_the_cover_shown()
// open + "B" on wall 0: tiles are ["Beta", "Bravo"], wall 1 still has 2 tiles.
// subtitle is "2 / 3". wall_play(card, 0) publishes id "a2"; wall_play(card, 1) "a3".

#[test] fn a_cover_lands_on_its_own_tile()
// With "B" typed, set_cover("https://x/a3.jpg", 1×1 image): only tile 1 has_cover.
// After close: only tile 2 ("Bravo") has_cover, and it was not asked for again.

#[test] fn the_ring_follows_the_item()
// With "B" typed, the now-playing sensor changes to source_id "a3": only tile 1 is current.

#[test] fn a_new_list_keeps_the_search()
// With "B" typed, items become a1 "Alpha", a4 "Blue": tiles ["Blue"], wall_play(0) → "a4".

#[test] fn a_rebuild_keeps_the_search()
// With "B" typed on wall 0, input_boolean.x turns on: the dashboard is rebuilt,
// wall 0 still shows ["Beta", "Bravo"] with its pad open, wall 1 is closed.

#[test] fn reset_shows_the_whole_wall()
// open + "B", then reset_wall_searches(): 3 tiles, search_open false, subtitle "3".

#[test] fn no_box_without_filter_or_items()
// can_search is false for filter: false, and for a wall whose items are empty.
```

- [ ] **Step 2: Run** `cargo test -p hada --features screenshot app::`. Expected: does not compile.

- [ ] **Step 3: Implement**

- Split `update_wall`. When the items changed it stores them and calls
  `search.set_items`. A new `show_wall(i)` then fills the tiles from
  `search.shown()`, sets the leaf (`subtitle` as "2 / 3" only when text is
  typed and hides something, `can_search = filter && !items.is_empty()`, the
  other search fields) and calls `request_covers(i)`. `wall_search` and
  `reset_wall_searches` change the search and call `show_wall`.
- These use positions, so they go through `search.shown()`: the now-playing
  ring in `update_wall`, `request_covers`, `set_cover`, `wall_play`.
- `request_covers`: clamp **both** ends of the range to the shown length. The
  last reported range can lie past the end of a filtered list. Keep `visible`
  as it is when the search changes: the card reports only when it moves.
- `rebuild`: before building, save `(text, open)` of each wall under its sensor
  id and how many earlier walls use the same sensor. After building, `resume`
  them before `update_wall`.
- `wall_timer: slint::Timer` in `App`, single shot of `WALL_SEARCH_RESET`,
  calling `reset_wall_searches`. Restart it on every `wall_search` call, and in
  `wall_play` and `wall_visible` when any search is open.

- [ ] **Step 4: Run the tests again,** expected PASS, then the three CI commands.
- [ ] **Step 5: Commit:** "Cover wall: filter the covers by the text searched"

---

### Task 4: Draw the box and the pad

**Files:** modify `cards.slint` (`WallCard`), `main.rs`, `scripts/screenshots.sh`.

**Interfaces:** consumes Task 3's `LeafCard` fields and `Actions.wall-search`.

- [ ] **Step 1: Add `--wall-search <text>`** to `main.rs`, hidden, documented as
  "--screenshot: open the search of the first cover wall and type this text
  (may be empty)". Handle it where `open_select` is handled, through
  `App::wall_search`. A character that matches nothing is an error (`bail!`).

- [ ] **Step 2: Draw it in `WallCard`**

- `search-h`: 58 px with `can-search` (box 48 px, 10 px below), else 0.
- `key-cols`: 13 if `inner >= 696px`, 9 if `>= 480px`, 7 if `>= 372px`, else 6.
- `pad-h`: with `search-open`, `key-rows * 54px + 8px`, else 0.
- Replace `Theme.pad + head` by a property `top` that adds both, in `grid-top`,
  the tiles' `y`, and the card's `height`.
- Box: `Theme.card-raised`, radius 10 px, magnify `\u{F0349}`, then "Search" in
  `Theme.text-dim`, or the text in `Theme.text` with a `Theme.accent` border
  while open. While open, two 52 px wide buttons at the right end: ⌫
  `\u{F0B5C}` (erase), then ✕ `\u{F0156}` (close). A tap on the closed box opens it.
- Key: enabled, `Theme.pressed` with `Theme.text`, and `Theme.primary` while
  pressed; dimmed, `Theme.card-raised` with `Theme.text-faint` and no
  `TouchArea` action. Radius 8 px, 18 px text.

- [ ] **Step 3: Render and look at the images**

Add to `scripts/screenshots.sh`, next to the cover wall ones, the `music` view
at 1024x600 and 600x1024 with `--wall-search SI`
(`cover-wall-search.png`, `portrait-cover-wall-search.png`), choosing
`--scroll` so the title is at the top. Run the script and compare with the
mockup: 10 / 60, only G and L lit, 13 and 9 keys to a row. Also look at:
- the closed box, and the existing cover wall images (tiles now 58 px lower);
- a copy of the states fixture in the scratchpad with 600 albums, scrolled far
  down, with the pad open and closed: no panic, no missing background or covers;
- a typed text with the view scrolled past the new end: the view must show the
  end of the content, not empty space.

- [ ] **Step 4: The three CI commands,** then commit with the new images in
  `docs/screenshots`: "Cover wall: search box and letter pad"

---

### Task 5: Documentation and a try on a touch screen

- [ ] **Step 1:** In `README.md`, the sentence on the cover wall says
  "`filter` and `max_height` are browser-only and ignored". Only `max_height`
  is now; add that `filter` shows a search box with a letter pad.
- [ ] **Step 2:** Try it by hand with `cargo run -p hada` and, by the
  maintainer, on a touch panel: tapping keys, scrolling the results, ✕, playing
  two albums in a row, the 60 second reset.
- [ ] **Step 3:** Remove the plan item and the three `cover-wall-search*` files
  in `docs/design/`. The three CI commands, then commit: "Cover wall search:
  documentation; plan item done"
- [ ] **Step 4:** Ask the maintainer before pushing and opening the pull request.
