# Cover wall search without a keyboard

Status: agreed on 2026-12-26. Being built (`feat/cover-wall-search`).

## Why

The browser's `custom:apple-music-wall-card` has a search box over the album
or playlist covers. hada leaves it out, because a wall panel has no keyboard,
so finding one album in a long wall means scrolling. Goal: reach any album or
playlist in a few taps, on the panel itself.

## What you see

![Mockup](cover-wall-search-mock.png)

The mockup uses hada's theme colours and the demo albums. It is a drawing, not
a hada screenshot: the real screenshots come with the PR.

Closed, the card gains one row, 48 px high, under its title. A tap on the box
opens a letter pad between the box and the covers. The mockup shows it after
`S` and `I`: only `G` and `L` lead anywhere, so the other keys are dimmed.

The pad is part of the card and pushes the covers down. It is not a window, so
the plan's rule about popups holds.

## Rules

**When it shows.** Unless the card says `filter: false`. The browser card's
default is `filter: true`, so walls that do not set the option get the box too.

**Matching.**
- Case, accents and punctuation are ignored: `E` finds "É", `DONT` finds
  "Don't". Letters such as ß, ø, æ and ł become ss, o, ae and l.
- Both the name and the artist are searched, always.
- The text typed must start at the start of a word. A word starts after a space
  or any punctuation except an apostrophe.
- It may run on into the next words, without a space: `THEB` and `BEA` both
  find "The Beatles". So the pad needs no space key.
- The covers keep their order.

This differs from the browser on purpose: there, the text may be anywhere in a
word. On a pad that would leave almost every letter lit after the first tap,
and the dimming would say nothing.

**Keys.**
- A to Z, always in the same place. A key that would leave no covers is dimmed
  and does nothing, so a search never ends empty.
- 0 to 9 follow Z, only when a name or artist on this wall has a digit.
- 13, 9 or 7 keys to a row: the most that leaves each key at least 48 px wide.
  A card too narrow for 7 gets 6. Keys are 48 px high, 6 px apart. A wall over
  the full width gets 13 to a row at 1024 × 600 (keys about 61 px wide) and 9
  at 600 × 1024 (about 56 px).

**Clearing.**
- ✕, a button at the right end of the box whenever the pad is open, clears the
  search and closes the pad at once.
- ⌫, beside it, removes the last character.
- After 60 seconds without a tap on the pad or a scroll of the wall, the search
  clears and the pad closes, so the next person finds the whole wall.
- Playing a cover leaves the search as it is: the next tap may be the album
  beside it. The 60 seconds start again.
- Each wall has its own search. It is not saved to disk, but it survives a
  rebuild of the dashboard while hada runs. hada rebuilds whenever a
  conditional card appears or disappears, which can happen just after a play.

**While a search is on**, a new list from the sensor is filtered with the same
text. If nothing matches any more, the search clears.

**An empty wall** (library still loading, entity missing) shows no box.

## Approaches considered

1. **Letter pad that dims dead ends** (chosen): few taps, large keys, always
   on the panel. More work than 2.
2. **A–Z strip that jumps to a letter**: the smallest change, but the wall
   would have to be sorted by name or artist, and a busy letter still means
   scrolling.
3. **Full on-screen keyboard**: familiar and reusable, but small keys at
   600 px, and it hides much of the wall.
4. **Typing on a phone** through a Home Assistant text helper: needs setup and
   a phone in hand. It could be added later beside the pad.

## How it fits hada

- **`hada-core/src/wall_search.rs`** (new): folding of names, matching, and the set of
  possible next characters, as plain functions with tests. Each item's folded
  text is computed once, when the list changes. A small table covers accented
  Latin letters, so there is no new dependency.
- **`normalise.rs`, `model.rs`**: read `filter` into `CardKind::CoverWall`, and
  replace the comment that says the box needs a keyboard.
- **`build_ui.rs`, `app.rs`**: `WallCard` keeps the search text and the list of
  items shown. Today a tile's position is also its position in `items` and
  `urls`. With a search it is not, so these four must go through the shown list:
  `update_wall`, `request_covers`, `set_cover` and `wall_play`. A miss there
  would play the wrong album or show the wrong cover.
- **`cards.slint`**: the box and the pad in `WallCard`. Their height is added
  to the card's height, to `grid-top` (which tiles are on screen) and to the
  tiles' `y`.
- **Covers after a key**: the card reports the tiles on screen only when the
  first or last position changes. A search can change the tiles and leave both
  as they were, so Rust asks for covers itself after each change.
- **Scroll position**: a search can make the view much shorter than the current
  scroll. The view must then scroll back to its new end, not show empty space.
  Slint 1.18's `Flickable` has code that does this (read in its source); the
  screenshots check that it works here.
- **No new attributes** in `KEPT_ATTRIBUTES`: the wall already reads `items`.
- The box and pad are drawn by hada, so Linux, Android and iOS get the same.

## Limits

- Names with no Latin letters or digits (Japanese, Cyrillic, …) cannot be
  searched, only scrolled to.
- This is for the cover wall only, not the option list of selects.

## Done when

- Tests cover: folding, word starts, running on into the next word, next
  characters, the `filter` default and `false`, and a search that stops
  matching when the list changes.
- A test plays a cover from a filtered wall and checks that the right item is
  published. Another checks that an arriving cover lands on the right tile.
- A new `--wall-search <text>` option for `--screenshot` opens the pad with
  that text. Images at 1024 × 600 and 600 × 1024 are looked at, with the pad
  open and closed, and with a long wall scrolled far down.
- `cargo test --workspace` passes.
- Tried on a touch screen: tapping keys, scrolling the results, ✕, the
  60 second reset.

The work is one PR. Its first commit adds the item to `docs/PLAN.md` as `doing`
with the branch name. The last one removes the item, this file and the
mockup, as was done for the light and media features.
