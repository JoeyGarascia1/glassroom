#!/bin/bash
# Everything that has to pass before a version is installed. `--fast` only checks that both halves
# compile; the pre-commit hook runs that. `--live` asks the real LM Studio and the real Hugging Face,
# whose answers can change with any update.
set -euo pipefail
cd "$(dirname "$0")/.."
# The last two are where Homebrew and the CMake app put their programs
export PATH="$HOME/.cargo/bin:$PATH:/opt/homebrew/bin:/Applications/CMake.app/Contents/bin"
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

# Loads the model named behind `--live`, or the smallest one here, and unloads it again
if [ "${1:-}" = "--live" ]; then
  unset GLASSROOM_TEST_USED_GB
  [ -z "${2:-}" ] || export GLASSROOM_LIVE_MODEL="$2"
  curl -fs -m 5 -o /dev/null http://127.0.0.1:1234/api/v1/models || {
    echo "LM Studio's server is off. Turn it on in LM Studio, under Developer, and try again." >&2
    exit 1
  }
  quietly cargo test -p glass-core --quiet --test live_lm_studio -- \
    --ignored --nocapture --test-threads=1
  quietly cargo test -p glass-core --quiet --lib -- --ignored --nocapture
  echo "All live checks passed."
  exit
fi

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
