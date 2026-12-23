# Notes for agents

Instructions for coding agents working on this repository. They live here
only: there is no CLAUDE.md, and none is to be added.

## The plan

[docs/PLAN.md](docs/PLAN.md) lists what hada does not yet do with a Lovelace
dashboard, by priority (P1 before P2 before P3, top to bottom inside each).

Picking up work:
- When asked to work on the plan without a named item, take the first item
  that is `todo` (not `doing`). Say which one before starting.
- Mark it `doing` with the branch name in the first commit of the branch, so
  two agents do not take the same item.
- Keep to the item's scope. Something else found on the way is a new item in
  the plan, not part of the PR.
- Never pick up anything under "Out of scope". hada opens no windows or
  popups on a tap, except the three the plan names (the option list of a
  select or mode dropdown, the confirmation prompt and the QR code for
  links); an item that turns out to need another is a question for the
  maintainer, not something to build.
- The plan is about anyone's dashboards: rank by how widely a card, feature
  or option is used, not by one installation.

Updating it, in the same PR as the feature (never in a later one):
- Item fully done: remove it. Git history keeps it.
- Partly done: set it to `partial` and leave only what is left under it.
- Gaps found while working: add them as items where their priority puts them,
  with what "done" means.
- If the work shows an item is ranked wrong, move it and say why in the PR.
- Keep the plan about hada and Home Assistant: no names of people, homes,
  devices or dashboards.

## Checks before a PR

- `cargo test --workspace`
- A change to how something is drawn: render it with `--screenshot` (see
  `scripts/screenshots.sh`) and look at the image. Long views and walls: also
  scrolled far down (`--scroll`).
- The state store keeps only the attributes listed in `KEPT_ATTRIBUTES`
  (`crates/hada-core/src/state.rs`): a feature reading a new attribute adds it
  there, or it never arrives (the UI shows nothing, with no error).
- The software renderer clips to plain rectangles (a clip's radius is
  ignored) and keeps rounded rectangles' clipping in 16 bits: no
  `border-radius` on anything that can grow taller than about 20000 px.
