#!/bin/sh
# Install the agent on a Linux child machine.
#   sudo ./deploy/install.sh            system service (recommended, cannot be stopped by the child)
#   ./deploy/install.sh --user          per-user service for trying it out
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
MODE=${1:-system}

# The toolchain may be project-local (./.tools) if rustup was installed for this repo.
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

echo "building release binary"
(cd "$ROOT/agent" && "$CARGO" build --release)
BIN="$ROOT/agent/target/release/guardian"
chmod 755 "$BIN"

if [ "$MODE" = "--user" ]; then
  install -Dm755 "$BIN" "$HOME/.local/bin/guardian"
  install -Dm644 "$ROOT/deploy/guardian-user.service" "$HOME/.config/systemd/user/guardian.service"
  if [ ! -f "$HOME/.config/guardian/guardian.json" ]; then
    install -Dm644 "$ROOT/agent/guardian.example.json" "$HOME/.config/guardian/guardian.json"
    echo "wrote $HOME/.config/guardian/guardian.json — set sync:false, edit blockedDomains"
  fi
  systemctl --user daemon-reload
  systemctl --user enable --now guardian.service
  echo "installed for $USER"
  echo "  config  $HOME/.config/guardian/guardian.json"
  echo "  data    $HOME/.local/share/guardian"
  echo "  log     tail -f $HOME/.local/share/guardian/guardian.log"
  echo "  stop    systemctl --user disable --now guardian.service"
  exit 0
fi

if [ "$(id -u)" -ne 0 ]; then
  echo "system install needs root: sudo $0" >&2
  exit 1
fi

# A root service reads root's home unless told otherwise, so ask whose profiles to read.
KID_HOME=${GUARDIAN_HOME:-}
if [ -z "$KID_HOME" ]; then
  DEFAULT_HOME=$(awk -F: '$3 >= 1000 && $3 < 60000 { print $6; exit }' /etc/passwd || true)
  printf "Child's home directory [%s]: " "${DEFAULT_HOME:-/home/child}"
  read -r KID_HOME || true
  [ -n "$KID_HOME" ] || KID_HOME=${DEFAULT_HOME:-/home/child}
fi

install -Dm755 "$BIN" /usr/local/bin/guardian
install -d -m750 /var/lib/guardian
install -d -m755 /etc/guardian
if [ ! -f /etc/guardian/guardian.json ]; then
  cat >/etc/guardian/guardian.json <<EOF
{
  "deviceName": "$(hostname)",
  "dataDir": "/var/lib/guardian",
  "homeDir": "$KID_HOME",
  "sync": false,
  "hostsPath": "/etc/hosts"
}
EOF
  chmod 644 /etc/guardian/guardian.json
else
  echo "kept existing /etc/guardian/guardian.json (check its homeDir is $KID_HOME)"
fi
install -m644 "$ROOT/deploy/guardian.service" /etc/systemd/system/guardian.service
systemctl daemon-reload
systemctl enable --now guardian.service
echo "installed"
echo "  config  /etc/guardian/guardian.json"
echo "  data    /var/lib/guardian"
echo "  log     tail -f /var/lib/guardian/guardian.log"
echo "  stop    sudo systemctl disable --now guardian.service"
