#!/usr/bin/env bash
# Render the demo dashboard to PNG without a display (software renderer).
# Usage: scripts/screenshots.sh [output-dir]   (default: docs/screenshots)
# Needs a build with the `screenshot` feature; the clock is pinned so the
# calendar and relative times look the same on every run.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT="${1:-docs/screenshots}"
mkdir -p "$OUT"
cargo build --quiet -p hada --features screenshot
BIN=target/debug/hada
export HADA_NOW=1794211200   # 2026-11-09 08:00 UTC, matches tests/fixtures/events.json
export TZ=UTC                # forecast labels use the local time zone
F=(--dashboard tests/fixtures/dashboard.yaml --states tests/fixtures/states.json
   --icons tests/fixtures/icons.json --events tests/fixtures/events.json
   --forecast tests/fixtures/forecast.json --templates tests/fixtures/templates.json
   --history tests/fixtures/history.json --areas tests/fixtures/areas.json
   --entity-registry tests/fixtures/entity_registry.json
   --artwork media_player.av_receiver=tests/fixtures/artwork.png
   --artwork image.apple_music_artwork=tests/fixtures/artwork.png
   --artwork camera.front_door=tests/fixtures/artwork.png
   --artwork picture:/local/living_room.jpg=tests/fixtures/artwork.png
   --covers tests/fixtures/covers)
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view home    --size 1024x600 --screenshot "$OUT/landscape-home.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view devices --size 1024x600 --screenshot "$OUT/landscape-devices.png"
# The whole Devices view, down to the media card with its album art.
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view devices --size 1024x1200 --screenshot "$OUT/devices-full.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view kiosk   --size 1024x600 --screenshot "$OUT/landscape-kiosk.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view kiosk   --size 600x1024 --screenshot "$OUT/portrait-kiosk.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view home    --size 600x1024 --screenshot "$OUT/portrait-home.png"
# Select entities, and the option list a tap on one opens.
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view music   --size 1024x600 --open-select select.apple_music_album --screenshot "$OUT/select-picker.png"
# The Apple Music cover wall (custom:apple-music-wall-card), scrolled to it.
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view music   --size 1024x600 --scroll 868 --screenshot "$OUT/cover-wall.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view music   --size 600x1024 --scroll 1022 --screenshot "$OUT/portrait-cover-wall.png"
# Its search, after S and I on the letter pad.
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view music   --size 1024x600 --scroll 868 --wall-search SI --screenshot "$OUT/cover-wall-search.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view music   --size 600x1024 --scroll 1022 --wall-search SI --screenshot "$OUT/portrait-cover-wall-search.png"
# A picture card showing an image entity (album art).
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view music   --size 600x1024 --scroll 300 --screenshot "$OUT/picture-card.png"
# Heading, nested stacks and visibility conditions (the wide-screen section shows in landscape).
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view rooms   --size 1024x600 --screenshot "$OUT/rooms.png"
# History and statistics graphs: labelled axes, ticks spaced to fit the width.
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view graphs  --size 1024x600 --screenshot "$OUT/graphs.png"
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view graphs  --size 600x1024 --screenshot "$OUT/portrait-graphs.png"
# Thermostat, light, entity, area, picture-entity and picture-glance cards.
"$BIN" "${F[@]}" --lang en --translations tests/fixtures/translations_en.json --view climate --size 1024x1600 --screenshot "$OUT/climate.png"
# The same portrait view in Italian, showing Home Assistant's own translations.
"$BIN" "${F[@]}" --lang it --view kiosk   --size 600x1024 \
  --translations tests/fixtures/translations_it.json --screenshot "$OUT/portrait-kiosk-it.png"
ls -l "$OUT"
