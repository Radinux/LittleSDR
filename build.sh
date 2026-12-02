#!/usr/bin/env bash
# Builds LittleSDR for the Linux desktop.
#
#   ./build.sh               the program and its archive: dist/LittleSDR-<version>-linux-x86_64.tar.gz
#                            (program, menu entry, icon, install.sh)
#   ./build.sh --install     the same, then installed for this user (applications menu)
#   ./build.sh --flatpak     the Flatpak, from the sources of this folder:
#                            dist/LittleSDR-<version>.flatpak (flatpak install --user that file)
#
# The Android app: cd apps/android && ./gradlew assembleRelease
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DIST="$ROOT/dist"
ID=io.github.Radinux.LittleSDR
INSTALL=0
FLATPAK=0
for a in "$@"; do
    case "$a" in
        --install) INSTALL=1 ;;
        --flatpak) FLATPAK=1 ;;
        -h | --help)
            sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "option inconnue : $a (--install, --flatpak)" >&2
            exit 2
            ;;
    esac
done

say() { printf '\033[1;33m▶ %s\033[0m\n' "$*"; }
fail() { printf '\033[1;31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

# The release's version: the app's (the Android one gives it)
VERSION="$(grep -m1 'versionName' "$ROOT/apps/android/app/build.gradle.kts" | sed 's/.*"\(.*\)".*/\1/')"
ARCH="$(uname -m)"
mkdir -p "$DIST"

if [ $FLATPAK -eq 1 ]; then
    command -v flatpak-builder >/dev/null || fail "flatpak-builder introuvable : sudo pacman -S flatpak-builder (ou ton gestionnaire de paquets)"
    python3 -c "import aiohttp, tomlkit" 2>/dev/null || fail "il faut python-aiohttp et python-tomlkit (pour la liste des crates Rust)"
    FP="$ROOT/packaging/flatpak"
    GEN="$FP/flatpak-cargo-generator.py"
    if [ ! -f "$GEN" ]; then
        say "Générateur des sources Rust (flatpak-builder-tools)"
        curl -fsSL -o "$GEN" https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py
    fi
    say "Liste des crates Rust (cargo-sources.json)"
    python3 "$GEN" "$ROOT/apps/desktop/Cargo.lock" -o "$FP/cargo-sources.json"
    # Built from this folder (the manifest for Flathub takes the git tag)
    LOCAL="$DIST/$ID.local.yml"
    python3 - "$FP/$ID.yml" "$LOCAL" "$ROOT" "$FP" <<'PY'
import sys, re
src, dst, root, fp = sys.argv[1:]
s = open(src).read()
s = re.sub(r"      - type: git\n        url: https://github.com/Radinux/LittleSDR.git\n        tag: [^\n]*\n", f"      - type: dir\n        path: {root}\n        skip:\n          - .flatpak-builder\n          - dist\n          - build\n          - apps/android/app/build\n          - apps/android/.gradle\n          - apps/android/build\n          - apps/desktop/target\n          - engine/target\n          - kit\n", s)
s = s.replace("      - cargo-sources.json", f"      - {fp}/cargo-sources.json")
open(dst, "w").write(s)
PY
    say "Flatpak (premier passage : le runtime et la chaîne Rust se téléchargent)"
    flatpak-builder --user --install-deps-from=flathub --force-clean --repo="$DIST/flatpak-repo" "$DIST/flatpak-build" "$LOCAL"
    flatpak build-bundle "$DIST/flatpak-repo" "$DIST/LittleSDR-$VERSION.flatpak" "$ID"
    say "dist/LittleSDR-$VERSION.flatpak  (flatpak install --user dist/LittleSDR-$VERSION.flatpak)"
    exit 0
fi

CARGO="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
[ -x "$CARGO" ] || fail "cargo introuvable : installe Rust (https://rustup.rs)"
say "LittleSDR $VERSION pour Linux"
(cd "$ROOT/apps/desktop" && "$CARGO" build --release)

say "Archive"
PKG="LittleSDR-$VERSION-linux-$ARCH"
STAGE="$DIST/$PKG"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp "$ROOT/apps/desktop/target/release/littlesdr-desktop" "$STAGE/"
cp "$ROOT/packaging/linux/$ID.desktop" "$ROOT/packaging/linux/$ID.svg" "$ROOT/packaging/linux/$ID.metainfo.xml" "$STAGE/"
install -m 755 "$ROOT/packaging/linux/install.sh" "$STAGE/install.sh"
cp "$ROOT/LICENSE" "$STAGE/"
cat > "$STAGE/LISEZMOI.txt" <<EOF
LittleSDR $VERSION pour Linux ($ARCH)

  ./install.sh            l'installe pour toi (menu des applications), sans root
  ./install.sh --remove   l'enlève
  ./littlesdr-desktop     le lance sans l'installer

Il utilise librtlsdr (clés RTL-SDR en USB) et libfaad (son DAB+) du système.
Pour une clé RTL-SDR sans être root : les règles udev du paquet rtl-sdr.
EOF
tar -C "$DIST" -czf "$DIST/$PKG.tar.gz" "$PKG"
rm -rf "$STAGE"
say "dist/$PKG.tar.gz"

if [ $INSTALL -eq 1 ]; then
    TMP="$(mktemp -d)"
    tar -C "$TMP" -xzf "$DIST/$PKG.tar.gz"
    "$TMP/$PKG/install.sh"
    rm -rf "$TMP"
fi
