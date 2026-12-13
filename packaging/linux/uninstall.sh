#!/usr/bin/env bash
# Stop ghar, remove its managed hosts block and service registration.
# Configuration, logs and timestamped hosts backups are always retained.
set -euo pipefail

BINDIR="/usr/local/bin"
CONFIG_DIR="/etc/ghar"
CONFIG_FILE="$CONFIG_DIR/config.toml"

for arg in "$@"; do
    case "$arg" in
        --help|-h)
            echo "Usage: sudo bash uninstall.sh"
            echo "Configuration and hosts backups under /etc are retained."
            exit 0
            ;;
        *) echo "Unknown argument: $arg" >&2; exit 2 ;;
    esac
done

if [[ ${EUID:-$(id -u)} -ne 0 ]]; then
    echo "ghar uninstaller: root privileges are required (try: sudo bash uninstall.sh)" >&2
    exit 1
fi

if command -v systemctl >/dev/null 2>&1 && [[ -f /etc/systemd/system/ghar.service ]]; then
    if ! systemctl stop ghar.service; then
        echo "Could not stop ghar.service; refusing to remove hosts entries while it may still run." >&2
        exit 1
    fi
    if systemctl is-active --quiet ghar.service; then
        echo "ghar.service is still active after stop; refusing to continue uninstall." >&2
        systemctl --no-pager --full status ghar.service || true
        exit 1
    fi
    systemctl disable ghar.service
    rm -f /etc/systemd/system/ghar.service
    systemctl daemon-reload || true
elif command -v rc-service >/dev/null 2>&1 && [[ -x /etc/init.d/ghar ]]; then
    if ! rc-service ghar stop; then
        echo "Could not stop the ghar OpenRC service; refusing to continue uninstall." >&2
        exit 1
    fi
    if rc-service ghar status >/dev/null 2>&1; then
        echo "ghar is still running after stop; refusing to continue uninstall." >&2
        exit 1
    fi
    rc-update del ghar default
    rm -f /etc/init.d/ghar
fi

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
CLEANUP_BIN=""
if [[ -x "$BINDIR/ghar" ]]; then
    CLEANUP_BIN="$BINDIR/ghar"
elif [[ -x "$SCRIPT_DIR/ghar" ]]; then
    CLEANUP_BIN="$SCRIPT_DIR/ghar"
    echo "Installed binary missing; using $CLEANUP_BIN for hosts cleanup"
fi

if [[ -n "$CLEANUP_BIN" ]]; then
    if [[ -f "$CONFIG_FILE" ]]; then
        "$CLEANUP_BIN" remove --config "$CONFIG_FILE" || {
            echo "Could not clean the ghar hosts block; inspect /etc/hosts for GHAR markers." >&2
            exit 1
        }
    else
        echo "Configuration is missing; cleaning only the built-in default hosts path."
        env -u GHAR_CONFIG "$CLEANUP_BIN" remove || {
            echo "Could not clean the ghar hosts block; inspect /etc/hosts for GHAR markers." >&2
            exit 1
        }
    fi
    rm -f "$BINDIR/ghar"
else
    echo "ghar binary not found; skipped hosts cleanup"
    echo "Run ghar remove manually or remove only the marked GHAR block from /etc/hosts." >&2
fi

echo "ghar uninstalled; $CONFIG_DIR and hosts backups were retained"
