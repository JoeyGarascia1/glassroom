#!/bin/bash
# Everything that has to pass before a version is installed. `--fast` only checks that both halves
# compile; the pre-commit hook runs that.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
# Tests must never start or stop the LM Studio on this Mac
export GLASSROOM_LMS_PATH=/nonexistent/lms
# They load pretend models, which must fit however little memory is free right now
export GLASSROOM_TEST_USED_GB=2
# The app can't be compiled without this folder, and a fresh checkout doesn't have it
mkdir -p dist

# Compiler messages only matter if the step fails: the old Objective-C calls alone fill a screen
quietly() {
  local messages
  { messages="$("$@" 2>&1 >&3)"; } 3>&1 || {
    echo "$messages" >&2
    exit 1
  }
}

# The message box: what is typed for a chat must stay with it. Takes less than a second
node --test --test-reporter=dot tests/window.test.mjs

if [ "${1:-}" = "--fast" ]; then
  npx tsc --noEmit
  quietly cargo check --workspace --quiet
  echo "Compiles."
  exit
fi

npm run build
# Only what is probably a mistake; matters of style don't stop anything
quietly cargo clippy --workspace --all-targets --quiet -- \
  -A warnings -D clippy::correctness -D clippy::suspicious
quietly cargo test --workspace --quiet
echo "All checks passed."
