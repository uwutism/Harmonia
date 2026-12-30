#!/usr/bin/env bash
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

mkdir -p "$PREFIX/bin" "$PREFIX/share/applications" "$PREFIX/share/icons/hicolor/256x256/apps" "$PREFIX/share/harmonia"

for bin in harmonia-desktop-client harmonia-desktop-lite harmonia-desktop-server harmonia-server; do
    if [[ -f "$SCRIPT_DIR/bin/$bin" ]]; then
        install -m 755 "$SCRIPT_DIR/bin/$bin" "$PREFIX/bin/$bin"
    fi
done

if [[ -f "$SCRIPT_DIR/share/icons/harmonia.png" ]]; then
    install -m 644 "$SCRIPT_DIR/share/icons/harmonia.png" "$PREFIX/share/icons/hicolor/256x256/apps/harmonia.png"
fi

for desktop in harmonia-client.desktop harmonia-lite.desktop harmonia-server.desktop; do
    if [[ -f "$SCRIPT_DIR/share/applications/$desktop" ]]; then
        install -m 644 "$SCRIPT_DIR/share/applications/$desktop" "$PREFIX/share/applications/$desktop"
    fi
done

if [[ -f "$SCRIPT_DIR/share/harmonia/config.example.toml" ]]; then
    install -m 644 "$SCRIPT_DIR/share/harmonia/config.example.toml" "$PREFIX/share/harmonia/config.example.toml"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$PREFIX/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Harmonia installed to $PREFIX"
echo "Make sure $PREFIX/bin is in your PATH."
