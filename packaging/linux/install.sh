#!/usr/bin/env bash
# Install ghar and register it as a system service. Run as root or via sudo.
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
BINDIR="/usr/local/bin"
CONFIG_DIR="/etc/ghar"
CONFIG_FILE="$CONFIG_DIR/config.toml"
SERVICE_FILE=/etc/systemd/system/ghar.service
OPENRC_FILE=/etc/init.d/ghar

if [[ ${EUID:-$(id -u)} -ne 0 ]]; then
    echo "ghar installer: root privileges are required (try: sudo bash install.sh)" >&2
    exit 1
fi
if [[ ! -f "$SCRIPT_DIR/ghar" ]]; then
    echo "ghar installer: ghar binary not found next to install.sh" >&2
    exit 1
fi

if [[ ! -f "$SCRIPT_DIR/ghar.toml.example" && ! -f "$CONFIG_FILE" ]]; then
    echo "ghar installer: missing ghar.toml.example" >&2
    exit 1
fi
"$SCRIPT_DIR/ghar" version >/dev/null

install -d -m 0755 "$BINDIR" "$CONFIG_DIR"
install -m 0755 "$SCRIPT_DIR/ghar" "$BINDIR/ghar"

if [[ ! -f "$CONFIG_FILE" ]]; then
    if [[ -f "$SCRIPT_DIR/ghar.toml.example" ]]; then
        install -m 0600 "$SCRIPT_DIR/ghar.toml.example" "$CONFIG_FILE"
    else
        echo "ghar installer: missing ghar.toml.example" >&2
        exit 1
    fi
    echo "Created $CONFIG_FILE"
else
    echo "Keeping existing $CONFIG_FILE"
fi

"$BINDIR/ghar" validate --config "$CONFIG_FILE"

if command -v systemctl >/dev/null 2>&1 && [[ -d /run/systemd/system ]]; then
    if [[ -f "$SCRIPT_DIR/ghar.service" ]]; then
        install -m 0644 "$SCRIPT_DIR/ghar.service" "$SERVICE_FILE"
    else
        echo "ghar installer: missing ghar.service" >&2
        exit 1
    fi
    systemctl daemon-reload
    systemctl enable ghar.service
    systemctl restart ghar.service
    sleep 2
    if ! systemctl is-active --quiet ghar.service; then
        echo "ghar.service did not remain active after startup." >&2
        systemctl --no-pager --full status ghar.service || true
        exit 1
    fi
    systemctl --no-pager --full status ghar.service || true
    echo "ghar installed and started: systemctl status ghar"
elif command -v rc-update >/dev/null 2>&1; then
    cat > "$OPENRC_FILE" <<'EOF'
#!/sbin/openrc-run
name="ghar"
description="GitHub auto resolver"
command="/usr/local/bin/ghar"
command_args="run --config /etc/ghar/config.toml"
command_background=true
pidfile="/run/ghar.pid"
output_log="/var/log/ghar.log"
error_log="/var/log/ghar.log"
depend() {
    need net
    after net-dns
}
EOF
    chmod 0755 "$OPENRC_FILE"
    rc-update add ghar default
    rc-service ghar restart
    echo "ghar installed and started: rc-service ghar status"
else
    echo "No running systemd or OpenRC detected. Binary and config are installed." >&2
    echo "Start manually: $BINDIR/ghar run --config $CONFIG_FILE" >&2
    exit 1
fi

echo "Preview hosts changes: $BINDIR/ghar once --config $CONFIG_FILE --dry-run"
