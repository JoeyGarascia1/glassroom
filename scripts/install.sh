#!/bin/bash
# Builds GLASSROOM, replaces the copy in /Applications and opens it. Your chats and settings stay
# where they are.
set -euo pipefail
cd "$(dirname "$0")/.."
# The last two are where Homebrew and the CMake app put their programs
export PATH="$HOME/.cargo/bin:$PATH:/opt/homebrew/bin:/Applications/CMake.app/Contents/bin"

apps="${GLASSROOM_APPS_DIR:-/Applications}"
certificate="GLASSROOM Local Signing"
bundle_id="com.glassroom.app"
built="target/release/bundle/macos/GLASSROOM.app"

# Everything that is missing at once, instead of a build that stops halfway
missing=0
need() {
  echo "Missing: $1" >&2
  echo "  $2" >&2
  missing=1
}
xcode-select -p >/dev/null 2>&1 || need "Apple's command line tools" "Run: xcode-select --install"
command -v cargo >/dev/null || need "Rust" "Get it from https://rustup.rs and open a new terminal window"
command -v npm >/dev/null || need "Node.js" "Get the installer from https://nodejs.org"
command -v cmake >/dev/null || need "CMake" "Get the app from https://cmake.org/download and put it in Applications"
if [ "$missing" = 1 ]; then
  echo "Nothing was changed. Install what is missing, then run this again." >&2
  exit 1
fi
[ -d node_modules ] || npm ci

# Claude and other apps start the same program with --mcp-stdio as their way in. Those copies belong
# to them and don't touch the chats, so they can stay.
app_is_open() {
  local pid command
  for pid in $(pgrep -x glassroom); do
    command="$(ps -o args= -p "$pid")" || continue
    [[ "$command" == *--mcp-stdio* ]] || return 0
  done
  return 1
}

echo "Once the new version is built, GLASSROOM quits. That cancels jobs that are still running."

if security find-identity -p codesigning | grep -qF "\"$certificate\""; then
  export APPLE_SIGNING_IDENTITY="$certificate"
else
  echo "There is no signing certificate, so macOS will ask for the microphone again after this."
  echo "To stop that, run scripts/signing-certificate.sh once."
fi

build() { npm run tauri:build -- --bundles app; }
# The first build fetches parts from the internet, and one of them gives up after 30 seconds
if ! build; then
  echo "The build failed. That can be a download that took too long, so here is a second try." >&2
  build
fi
codesign --verify --strict "$built"

osascript -e "if application id \"$bundle_id\" is running then tell application id \"$bundle_id\" to quit" \
  >/dev/null 2>&1 || true
# Quitting saves chats and frees models first, which takes up to 6 seconds
for _ in $(seq 20); do
  app_is_open || break
  sleep 0.5
done
if app_is_open; then
  echo "GLASSROOM is still open, so nothing was replaced. Quit it (a copy from tauri:dev counts too), then run this again." >&2
  exit 1
fi

# The new version is complete before the old one goes, for example when the disk is full
mkdir -p "$apps"
fresh="$(mktemp -d "$apps/.glassroom-XXXXXX")"
trap 'rm -rf "$fresh"' EXIT
ditto "$built" "$fresh/GLASSROOM.app"
# The old version goes to the Trash, so you can put it back
if [ -e "$apps/GLASSROOM.app" ]; then
  trash "$apps/GLASSROOM.app"
fi
mv "$fresh/GLASSROOM.app" "$apps/GLASSROOM.app"
open "$apps/GLASSROOM.app"
echo "Installed in $apps."
if pgrep -fq "glassroom --mcp-stdio"; then
  echo "Claude or another app is still connected through the old version. Restart it when it suits you."
fi
