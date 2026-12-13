#!/usr/bin/env bash
# Build ghar and create deployable Linux/Windows archives in dist/.
# This never installs a service, changes hosts, or requires root.
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
cd "$ROOT"

ARCH="x86_64"
DO_LINUX=1
DO_WINDOWS=1
SKIP_TESTS=0
SKIP_CHECKS=0

usage() {
    cat <<'EOF'
Usage: ./package.sh [options]

Options:
  --arch ARCH        x86_64 (default) or aarch64
  --linux-only       Build only Linux for the selected architecture
  --windows-only     Build only Windows for the selected architecture
  --skip-tests       Skip cargo test (Clippy still runs)
  --skip-checks      Skip tests and Clippy
  -h, --help         Show this help

Requirements:
  Rust stable, cargo, and the corresponding rust-std targets.
  Windows cross-build on Linux: the MinGW GCC for the selected target:
    x86_64-w64-mingw32-gcc or aarch64-w64-mingw32-gcc

Output:
  dist/ghar-linux-<arch>.tar.gz
  dist/ghar-windows-<arch>.zip
  dist/SHA256SUMS
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --arch)
            [[ $# -ge 2 ]] || { echo "--arch requires a value" >&2; exit 2; }
            ARCH="$2"
            shift 2
            continue
            ;;
        --arch=*) ARCH="${1#*=}" ;;
        --linux-only) DO_LINUX=1; DO_WINDOWS=0 ;;
        --windows-only) DO_LINUX=0; DO_WINDOWS=1 ;;
        --skip-tests) SKIP_TESTS=1 ;;
        --skip-checks) SKIP_CHECKS=1; SKIP_TESTS=1 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

case "$ARCH" in
    x86_64)
        LINUX_TARGET="x86_64-unknown-linux-gnu"
        WINDOWS_TARGET="x86_64-pc-windows-gnu"
        MINGW_ARCH="x86_64"
        ELF_MACHINE="Advanced Micro Devices X86-64"
        PE_MACHINE="pei-x86-64"
        ;;
    aarch64)
        LINUX_TARGET="aarch64-unknown-linux-gnu"
        WINDOWS_TARGET="aarch64-pc-windows-gnu"
        MINGW_ARCH="aarch64"
        ELF_MACHINE="AArch64"
        PE_MACHINE="aarch64"
        ;;
    *)
        echo "Unsupported architecture: $ARCH (expected x86_64 or aarch64)" >&2
        exit 2
        ;;
esac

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
    MINGW_CC="${MINGW_ARCH}-w64-mingw32-gcc"
    MINGW_OBJDUMP="${MINGW_ARCH}-w64-mingw32-objdump"
    if ! command -v "$MINGW_CC" >/dev/null 2>&1; then
        echo "package.sh: $MINGW_CC not found; use --linux-only or install the ARM64/x64 MinGW toolchain." >&2
        exit 1
    fi
    TARGET_ENV="${WINDOWS_TARGET^^}"
    TARGET_ENV="${TARGET_ENV//-/_}"
    LINKER_VAR="CARGO_TARGET_${TARGET_ENV}_LINKER"
    if [[ -z "${!LINKER_VAR:-}" ]]; then
        export "$LINKER_VAR=$MINGW_CC"
    fi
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
LINUX_NAME="ghar-linux-$ARCH"
WINDOWS_NAME="ghar-windows-$ARCH"
LINUX_DIR="$DIST/$LINUX_NAME"
WINDOWS_DIR="$DIST/$WINDOWS_NAME"
mkdir -p "$DIST"

check_linux_binary() {
    local binary="$1"
    [[ -x "$binary" ]] || { echo "package.sh: missing Linux binary $binary" >&2; exit 1; }
    if command -v readelf >/dev/null 2>&1; then
        LC_ALL=C readelf -h "$binary" | grep -q "Machine:.*$ELF_MACHINE" \
            || { echo "package.sh: $binary is not Linux $ARCH" >&2; exit 1; }
    fi
}

check_windows_binary() {
    local binary="$1"
    [[ -f "$binary" ]] || { echo "package.sh: missing Windows binary $binary" >&2; exit 1; }
    if command -v "$MINGW_OBJDUMP" >/dev/null 2>&1; then
        "$MINGW_OBJDUMP" -f "$binary" | grep -q "$PE_MACHINE" \
            || { echo "package.sh: $binary is not Windows $ARCH" >&2; exit 1; }
    fi
}

if [[ "$DO_LINUX" -eq 1 ]]; then
    echo "==> Building Linux $ARCH"
    cargo build --release --target "$LINUX_TARGET"
    check_linux_binary "target/$LINUX_TARGET/release/ghar"
    rm -rf "$LINUX_DIR"
    mkdir -p "$LINUX_DIR"
    install -m 0755 "target/$LINUX_TARGET/release/ghar" "$LINUX_DIR/ghar"
    install -m 0600 packaging/ghar.toml.example "$LINUX_DIR/ghar.toml.example"
    install -m 0644 packaging/linux/ghar.service "$LINUX_DIR/ghar.service"
    install -m 0755 packaging/linux/install.sh "$LINUX_DIR/install.sh"
    install -m 0755 packaging/linux/uninstall.sh "$LINUX_DIR/uninstall.sh"
    tar -C "$DIST" -czf "$DIST/$LINUX_NAME.tar.gz" "$LINUX_NAME"
    echo "    $DIST/$LINUX_NAME.tar.gz"
fi

if [[ "$DO_WINDOWS" -eq 1 ]]; then
    echo "==> Building Windows $ARCH"
    cargo build --release --target "$WINDOWS_TARGET"
    check_windows_binary "target/$WINDOWS_TARGET/release/ghar.exe"
    rm -rf "$WINDOWS_DIR"
    mkdir -p "$WINDOWS_DIR"
    install -m 0755 "target/$WINDOWS_TARGET/release/ghar.exe" "$WINDOWS_DIR/ghar.exe"
    install -m 0644 packaging/windows/ghar.toml.example "$WINDOWS_DIR/ghar.toml.example"
    install -m 0644 packaging/windows/install.cmd "$WINDOWS_DIR/install.cmd"
    install -m 0644 packaging/windows/uninstall.cmd "$WINDOWS_DIR/uninstall.cmd"

    if command -v zip >/dev/null 2>&1; then
        rm -f "$DIST/$WINDOWS_NAME.zip"
        (cd "$DIST" && zip -q -9 -r "$WINDOWS_NAME.zip" "$WINDOWS_NAME")
    elif command -v python3 >/dev/null 2>&1; then
        python3 - "$DIST" "$WINDOWS_NAME" <<'PY'
from pathlib import Path
import sys
import zipfile

dist = Path(sys.argv[1])
name = sys.argv[2]
root = dist / name
with zipfile.ZipFile(dist / f"{name}.zip", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
    for path in sorted(root.rglob("*")):
        if path.is_file():
            archive.write(path, path.relative_to(dist).as_posix())
PY
    else
        echo "package.sh: zip or python3 is required to create the Windows ZIP" >&2
        exit 1
    fi
    echo "    $DIST/$WINDOWS_NAME.zip"
fi

echo "==> Generating SHA256SUMS"
SUMS="$DIST/SHA256SUMS"
: > "$SUMS"
archives=()
[[ "$DO_LINUX" -eq 1 ]] && archives+=("$LINUX_NAME.tar.gz")
[[ "$DO_WINDOWS" -eq 1 ]] && archives+=("$WINDOWS_NAME.zip")
for archive in "${archives[@]}"; do
    (cd "$DIST" && sha256sum "$archive" >> SHA256SUMS)
done
(cd "$DIST" && sha256sum -c SHA256SUMS)
echo "==> Done"
