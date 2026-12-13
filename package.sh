#!/usr/bin/env bash
# Build ghar and create deployable Linux/Windows archives in dist/.
# This never installs a service, changes hosts, or requires root.
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
cd "$ROOT"

LINUX_TARGET="x86_64-unknown-linux-gnu"
WINDOWS_TARGET="x86_64-pc-windows-gnu"
DO_LINUX=1
DO_WINDOWS=1
SKIP_TESTS=0
SKIP_CHECKS=0

usage() {
    cat <<'EOF'
Usage: ./package.sh [options]

Options:
  --linux-only       Build only Linux x86_64
  --windows-only     Build only Windows x86_64 (GNU cross target)
  --skip-tests       Skip cargo test (Clippy still runs)
  --skip-checks      Skip tests and Clippy
  -h, --help         Show this help

Requirements for both platforms:
  Rust stable, cargo, and the corresponding rust-std targets.
  Windows cross-build on Linux/macOS: x86_64-w64-mingw32-gcc and:
    rustup target add x86_64-pc-windows-gnu

Output:
  dist/ghar-linux-x86_64.tar.gz
  dist/ghar-windows-x86_64.zip
  dist/SHA256SUMS
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --linux-only) DO_LINUX=1; DO_WINDOWS=0 ;;
        --windows-only) DO_LINUX=0; DO_WINDOWS=1 ;;
        --skip-tests) SKIP_TESTS=1 ;;
        --skip-checks) SKIP_CHECKS=1; SKIP_TESTS=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

command -v cargo >/dev/null 2>&1 || {
    echo "package.sh: cargo not found in PATH" >&2
    exit 1
}

if [[ "$SKIP_CHECKS" -eq 0 ]]; then
    cargo fmt -- --check
    if [[ "$SKIP_TESTS" -eq 0 ]]; then
        cargo test --all-targets
    fi
    cargo clippy --all-targets -- -D warnings
fi

if [[ "$DO_WINDOWS" -eq 1 ]]; then
    if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
        echo "package.sh: x86_64-w64-mingw32-gcc not found; use --linux-only or install MinGW." >&2
        exit 1
    fi
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}"
    if [[ "$SKIP_CHECKS" -eq 0 ]]; then
        cargo clippy --target "$WINDOWS_TARGET" --all-targets -- -D warnings
    fi
fi

for file in \
    packaging/ghar.toml.example \
    packaging/linux/ghar.service \
    packaging/linux/install.sh \
    packaging/linux/uninstall.sh \
    packaging/windows/ghar.toml.example \
    packaging/windows/install.cmd \
    packaging/windows/uninstall.cmd; do
    [[ -f "$file" ]] || { echo "package.sh: missing $file" >&2; exit 1; }
done

DIST="$ROOT/dist"
LINUX_DIR="$DIST/ghar-linux-x86_64"
WINDOWS_DIR="$DIST/ghar-windows-x86_64"
mkdir -p "$DIST"

check_linux_binary() {
    local binary="$1"
    [[ -x "$binary" ]] || { echo "package.sh: missing Linux binary $binary" >&2; exit 1; }
    if command -v readelf >/dev/null 2>&1; then
        LC_ALL=C readelf -h "$binary" | grep -q 'Machine:.*Advanced Micro Devices X86-64' \
            || { echo "package.sh: $binary is not Linux x86_64" >&2; exit 1; }
    fi
}

check_windows_binary() {
    local binary="$1"
    [[ -f "$binary" ]] || { echo "package.sh: missing Windows binary $binary" >&2; exit 1; }
    if command -v x86_64-w64-mingw32-objdump >/dev/null 2>&1; then
        x86_64-w64-mingw32-objdump -f "$binary" | grep -q 'pei-x86-64' \
            || { echo "package.sh: $binary is not Windows x86_64" >&2; exit 1; }
    fi
}

if [[ "$DO_LINUX" -eq 1 ]]; then
    echo "==> Building Linux x86_64"
    cargo build --release --target "$LINUX_TARGET"
    check_linux_binary "target/$LINUX_TARGET/release/ghar"
    rm -rf "$LINUX_DIR"
    mkdir -p "$LINUX_DIR"
    install -m 0755 "target/$LINUX_TARGET/release/ghar" "$LINUX_DIR/ghar"
    install -m 0600 packaging/ghar.toml.example "$LINUX_DIR/ghar.toml.example"
    install -m 0644 packaging/linux/ghar.service "$LINUX_DIR/ghar.service"
    install -m 0755 packaging/linux/install.sh "$LINUX_DIR/install.sh"
    install -m 0755 packaging/linux/uninstall.sh "$LINUX_DIR/uninstall.sh"
    tar -C "$DIST" -czf "$DIST/ghar-linux-x86_64.tar.gz" "ghar-linux-x86_64"
    echo "    $DIST/ghar-linux-x86_64.tar.gz"
fi

if [[ "$DO_WINDOWS" -eq 1 ]]; then
    echo "==> Building Windows x86_64"
    cargo build --release --target "$WINDOWS_TARGET"
    check_windows_binary "target/$WINDOWS_TARGET/release/ghar.exe"
    rm -rf "$WINDOWS_DIR"
    mkdir -p "$WINDOWS_DIR"
    install -m 0755 "target/$WINDOWS_TARGET/release/ghar.exe" "$WINDOWS_DIR/ghar.exe"
    install -m 0644 packaging/windows/ghar.toml.example "$WINDOWS_DIR/ghar.toml.example"
    install -m 0644 packaging/windows/install.cmd "$WINDOWS_DIR/install.cmd"
    install -m 0644 packaging/windows/uninstall.cmd "$WINDOWS_DIR/uninstall.cmd"

    if command -v zip >/dev/null 2>&1; then
        rm -f "$DIST/ghar-windows-x86_64.zip"
        (cd "$DIST" && zip -q -9 -r ghar-windows-x86_64.zip ghar-windows-x86_64)
    elif command -v python3 >/dev/null 2>&1; then
        python3 - "$DIST" <<'PY'
from pathlib import Path
import sys
import zipfile

dist = Path(sys.argv[1])
root = dist / "ghar-windows-x86_64"
with zipfile.ZipFile(dist / "ghar-windows-x86_64.zip", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
    for path in sorted(root.rglob("*")):
        if path.is_file():
            archive.write(path, path.relative_to(dist).as_posix())
PY
    else
        echo "package.sh: zip or python3 is required to create the Windows ZIP" >&2
        exit 1
    fi
    echo "    $DIST/ghar-windows-x86_64.zip"
fi

echo "==> Generating SHA256SUMS"
: > "$DIST/SHA256SUMS"
archives=()
[[ "$DO_LINUX" -eq 1 ]] && archives+=(ghar-linux-x86_64.tar.gz)
[[ "$DO_WINDOWS" -eq 1 ]] && archives+=(ghar-windows-x86_64.zip)
for archive in "${archives[@]}"; do
    (cd "$DIST" && sha256sum "$archive" >> SHA256SUMS)
done
(cd "$DIST" && sha256sum -c SHA256SUMS)
echo "==> Done"
