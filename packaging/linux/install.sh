#!/usr/bin/env bash
# Installs LittleSDR for this user (no root): the program in ~/.local/bin, the menu entry and
# the icon. ./install.sh --remove takes them away again.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ID=io.github.Radinux.LittleSDR
BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
ICONS="$HOME/.local/share/icons/hicolor/scalable/apps"

if [ "${1:-}" = "--remove" ]; then
    rm -f "$BIN/littlesdr-desktop" "$APPS/$ID.desktop" "$ICONS/$ID.svg"
    echo "LittleSDR désinstallé (tes réglages restent dans ~/.local/share/littlesdr)"
    exit 0
fi

mkdir -p "$BIN" "$APPS" "$ICONS"
install -m 755 "$HERE/littlesdr-desktop" "$BIN/littlesdr-desktop"
install -m 644 "$HERE/$ID.svg" "$ICONS/$ID.svg"
sed "s|^Exec=.*|Exec=$BIN/littlesdr-desktop|" "$HERE/$ID.desktop" > "$APPS/$ID.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS" >/dev/null 2>&1 || true
echo "LittleSDR installé : il est dans le menu des applications."

# What the program needs from the system
# (read once: grep -q on a pipe stops early, and pipefail took that for a failure)
libs="$(ldconfig -p 2>/dev/null || true)"
missing=""
grep -q librtlsdr <<<"$libs" || missing="$missing\n  · librtlsdr (clés RTL-SDR en USB) : paquet rtl-sdr"
grep -q libfaad <<<"$libs" || missing="$missing\n  · libfaad (son DAB+) : paquet faad2"
[ -n "$missing" ] && printf "À installer pour tout avoir :$missing\n"
exit 0
