#!/usr/bin/env bash
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"

rm -f \
    "$PREFIX/bin/harmonia-desktop-client" \
    "$PREFIX/bin/harmonia-desktop-lite" \
    "$PREFIX/bin/harmonia-desktop-server" \
    "$PREFIX/bin/harmonia-server" \
    "$PREFIX/share/applications/harmonia-client.desktop" \
    "$PREFIX/bin/harmonia" \
    "$PREFIX/share/applications/harmonia-lite.desktop" \
    "$PREFIX/share/applications/harmonia-server.desktop" \
    "$PREFIX/share/icons/hicolor/256x256/apps/harmonia.png"
rm -rf "$PREFIX/share/harmonia"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
fi

echo "Harmonia removed from $PREFIX"
