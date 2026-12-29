#!/usr/bin/env bash
# Renders the diagrams of docs/OVERVIEW.md: docs/images/architecture/*.mmd -> *.svg.
#
#   scripts/render-diagrams.sh            render the diagrams whose source changed
#   scripts/render-diagrams.sh --all      render every diagram
#   scripts/render-diagrams.sh --check    name the diagrams that are out of date; exit 1 if any
#                                         (compares hashes: needs none of the tools below)
#
# How: Mermaid (mermaid-cli, run through npx) draws a diagram in headless Chromium and prints it
# as a PDF, and pdftocairo turns the PDF into an SVG. Mermaid's own SVG is not used: it relies on
# a style sheet and on HTML labels (foreignObject), and MuPDF, which draws refdesk's Markdown
# view, supports neither, so the boxes come out black and the text is missing. The SVG made from
# the PDF holds only paths with their colours as attributes, text included, so it looks the same
# on GitHub, in refdesk and on a machine without the fonts.
#
# Needs: node (npx), pdftocairo (poppler-utils) and the font "Noto Sans CJK KR" for the labels.
# The first run downloads mermaid-cli and its Chromium (into ~/.npm and ~/.cache/puppeteer).
# Chromium runs without its sandbox, which Ubuntu's limit on user namespaces breaks; it only
# loads the diagram sources of this repository.
#
# Every SVG carries the hash of what it was made from (the source, mermaid.json and the
# mermaid-cli version) in a comment; that is what --check and the default mode compare. After a
# change to this script itself, render with --all.

set -euo pipefail

MERMAID_CLI_VERSION=12.2.0

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
DIR="$ROOT/docs/images/architecture"
CONFIG="$DIR/mermaid.json"

mode=changed
case "${1:-}" in
  "") ;;
  --all) mode=all ;;
  --check) mode=check ;;
  -h | --help)
    sed -n '2,7p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  *)
    echo "render-diagrams.sh: unknown argument: $1" >&2
    exit 2
    ;;
esac

# The hash of everything the picture of `$1` depends on.
source_hash() {
  { cat "$1" "$CONFIG"; echo "mermaid-cli $MERMAID_CLI_VERSION"; } | sha256sum | cut -d' ' -f1
}

# The hash recorded in the SVG `$1`; empty when there is none.
recorded_hash() {
  [ -f "$1" ] || return 0
  sed -n 's/^<!-- .*source-sha256: \([0-9a-f]\{64\}\) -->$/\1/p' "$1" | head -1
}

shopt -s nullglob
sources=("$DIR"/*.mmd)
[ ${#sources[@]} -gt 0 ] || { echo "render-diagrams.sh: no diagrams in $DIR" >&2; exit 1; }

stale=()
for src in "${sources[@]}"; do
  svg="${src%.mmd}.svg"
  if [ "$mode" = all ] || [ "$(recorded_hash "$svg")" != "$(source_hash "$src")" ]; then
    stale+=("$src")
  fi
done

if [ "$mode" = check ]; then
  if [ ${#stale[@]} -gt 0 ]; then
    for src in "${stale[@]}"; do
      echo "out of date: docs/images/architecture/$(basename "${src%.mmd}.svg")" >&2
    done
    echo "render-diagrams.sh: run scripts/render-diagrams.sh and commit the SVG files" >&2
    exit 1
  fi
  echo "render-diagrams.sh: ${#sources[@]} diagrams are up to date"
  exit 0
fi

if [ ${#stale[@]} -eq 0 ]; then
  echo "render-diagrams.sh: nothing to do (${#sources[@]} diagrams are up to date)"
  exit 0
fi

for tool in npx pdftocairo; do
  command -v "$tool" >/dev/null || { echo "render-diagrams.sh: $tool is not installed" >&2; exit 1; }
done

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
printf '{"args":["--no-sandbox"]}\n' >"$TMP/puppeteer.json"

for src in "${stale[@]}"; do
  name=$(basename "${src%.mmd}")
  svg="$DIR/$name.svg"
  echo "rendering $name"
  npx -y "@mermaid-js/mermaid-cli@$MERMAID_CLI_VERSION" --quiet \
    --puppeteerConfigFile "$TMP/puppeteer.json" --configFile "$CONFIG" \
    --input "$src" --output "$TMP/$name.pdf"
  pdftocairo -svg "$TMP/$name.pdf" "$TMP/$name.svg"
  # pdftocairo names its glyphs, clips and masks the same in every file (glyph-0-0, clip-0 ...).
  # refdesk puts the pictures of a Markdown document into one HTML page, where equal ids of two
  # pictures collide and the text of one is drawn with the glyphs of another. So every id gets
  # the diagram's name in front. The comment goes after the XML declaration (the first line).
  {
    sed -n '1p' "$TMP/$name.svg"
    echo "<!-- Made by scripts/render-diagrams.sh from $name.mmd; do not edit. source-sha256: $(source_hash "$src") -->"
    sed '1d' "$TMP/$name.svg" |
      sed -e "s/ id=\"/ id=\"$name-/g" -e "s/href=\"#/href=\"#$name-/g" -e "s/url(#/url(#$name-/g"
  } >"$TMP/$name.out.svg"
  mv "$TMP/$name.out.svg" "$svg"
done
echo "render-diagrams.sh: rendered ${#stale[@]} of ${#sources[@]} diagrams"
