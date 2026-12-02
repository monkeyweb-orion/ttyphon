#!/usr/bin/env bash
set -euo pipefail
umask 022

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)"
ARCH="$(uname -m)"
APPDIR="$ROOT_DIR/dist/ttyphon.AppDir"
OUT_APPIMAGE="$ROOT_DIR/dist/ttyphon-${VERSION}-${ARCH}.AppImage"

if [[ ! -x "$ROOT_DIR/target/release/ttyphon" ]]; then
    cargo build --release
fi

rm -rf "$APPDIR"
mkdir -p "$APPDIR" "$ROOT_DIR/dist"

make install DESTDIR="$APPDIR" PREFIX=/usr

cp "$APPDIR/usr/share/applications/ttyphon.desktop" "$APPDIR/ttyphon.desktop"
cp "$APPDIR/usr/share/icons/hicolor/scalable/apps/ttyphon.svg" "$APPDIR/ttyphon.svg"
ln -sf ttyphon.svg "$APPDIR/.DirIcon"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export TERMINFO_DIRS="${HERE}/usr/share/terminfo:${TERMINFO_DIRS:-/usr/share/terminfo}"
exec "${HERE}/usr/bin/ttyphon" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

if command -v appimagetool >/dev/null 2>&1; then
    ARCH="$ARCH" appimagetool "$APPDIR" "$OUT_APPIMAGE"
    echo "Built AppImage: $OUT_APPIMAGE"
else
    echo "Prepared AppDir at $APPDIR (install appimagetool to pack $OUT_APPIMAGE)."
fi
