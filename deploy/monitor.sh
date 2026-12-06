#!/bin/sh
# Parent switch for a system install.
#   sudo ./deploy/monitor.sh off     you use the laptop: stop collecting, unblock sites
#   sudo ./deploy/monitor.sh on      hand it to the child: block sites, start collecting
#   ./deploy/monitor.sh status
set -eu

MODE=${1:-status}
BIN=/usr/local/bin/guardian
CFG=/etc/guardian/guardian.json

need_root() {
  if [ "$(id -u)" -ne 0 ]; then
    echo "needs root: sudo $0 $MODE" >&2
    exit 1
  fi
}

case "$MODE" in
  off)
    need_root
    systemctl stop guardian.service 2>/dev/null || true
    "$BIN" --config "$CFG" block clear
    echo "monitoring OFF — agent stopped, /etc/hosts block removed"
    echo "what was already journaled stays in /var/lib/guardian"
    ;;
  on)
    need_root
    "$BIN" --config "$CFG" block apply
    systemctl start guardian.service
    echo "monitoring ON — blocklist applied, agent running"
    ;;
  status)
    printf 'service  '
    systemctl is-active guardian.service 2>/dev/null || true
    printf 'enabled  '
    systemctl is-enabled guardian.service 2>/dev/null || true
    if grep -q ">>> guardian-blocklist >>>" /etc/hosts 2>/dev/null; then
      echo 'hosts    blocked'
    else
      echo 'hosts    not blocked'
    fi
    ;;
  *)
    echo "usage: $0 on|off|status" >&2
    exit 2
    ;;
esac
