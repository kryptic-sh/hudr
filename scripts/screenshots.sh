#!/usr/bin/env bash
# Regenerates the README screenshot, docs/images/preview.png: `hudr preview`
# with the default config (theme, icons, colors), screenshotted in a real
# terminal by scripts/screenshots.tape.
#
# Needs vhs (github.com/charmbracelet/vhs) with its ttyd and ffmpeg, and Hack
# Nerd Font Mono installed for fontconfig. Runs on Linux, WSL included.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
# Cargo's own answer, absolute, honouring CARGO_TARGET_DIR and build.target-dir.
target=$(cargo metadata --no-deps --format-version 1 --manifest-path "$root/Cargo.toml" |
  sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
[ -n "$target" ] || {
  echo "screenshots.sh: no target_directory from cargo metadata" >&2
  exit 1
}

command -v vhs >/dev/null || {
  echo "screenshots.sh: vhs not found on PATH" >&2
  exit 1
}
# Without the font vhs falls back silently and every icon renders as a box.
# grep reads all of fc-list (no -q), so pipefail sees no SIGPIPE from it.
fc-list | grep "Hack Nerd Font Mono" >/dev/null || {
  echo "screenshots.sh: Hack Nerd Font Mono not installed for fontconfig" >&2
  exit 1
}

cargo build --quiet --manifest-path "$root/Cargo.toml"
mkdir -p "$target/screenshots" "$root/docs/images"
: >"$target/screenshots/empty.toml"

cd "$root"
HUDR="$target/debug/hudr" HUDR_CONFIG="$target/screenshots/empty.toml" \
  vhs scripts/screenshots.tape
