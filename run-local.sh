#!/bin/sh
# Run the agent in local test mode: journal, log and blocklist stay in ./test-data.
# No Convex, no root, no system changes. Ctrl-C stops it.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$ROOT"
BIN=agent/target/release/guardian

needs_build=0
[ -x "$BIN" ] || needs_build=1
if [ "$needs_build" = 0 ] && find agent/src agent/Cargo.toml -newer "$BIN" 2>/dev/null | grep -q .; then
  needs_build=1
fi

if [ "$needs_build" = 1 ]; then
  if command -v cargo >/dev/null 2>&1; then
    CARGO=cargo
  elif [ -x "$ROOT/.tools/cargo/bin/cargo" ]; then
    CARGO_HOME="$ROOT/.tools/cargo"
    RUSTUP_HOME="$ROOT/.tools/rustup"
    export CARGO_HOME RUSTUP_HOME
    CARGO="$ROOT/.tools/cargo/bin/cargo"
  else
    echo "cargo not found. Install Rust: https://rustup.rs" >&2
    exit 1
  fi
  echo "building guardian (first run or code changed)..."
  (cd agent && "$CARGO" build --release)
fi

mkdir -p test-data
echo "guardian test mode — local only, nothing leaves this machine"
echo "  log      $ROOT/test-data/guardian.log"
echo "  visits   $ROOT/test-data/journal.jsonl"
echo "  timeline ./agent/target/release/guardian --config guardian.local.json history --since 1d --html test-data/timeline.html"
echo "Browse in Chrome/Chromium/Brave/Edge/Firefox, then watch the scan lines below."
echo "Ctrl-C stops it."
echo

exec "$BIN" --config "$ROOT/guardian.local.json" run
