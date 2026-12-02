#!/usr/bin/env bash
set -euo pipefail
umask 022

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)"
DPKG_ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
STAGE_DIR="$ROOT_DIR/dist/deb-stage"
OUT_DEB="$ROOT_DIR/dist/ttyphon_${VERSION}_${DPKG_ARCH}.deb"

if [[ ! -x "$ROOT_DIR/target/release/ttyphon" ]]; then
    echo "Release binary not found; running cargo build --release..."
    cargo build --release
fi

rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR/DEBIAN" "$ROOT_DIR/dist"

make install DESTDIR="$STAGE_DIR" PREFIX=/usr

# Compress manpage as required by Debian Policy
if [[ -f "$STAGE_DIR/usr/share/man/man1/ttyphon.1" ]]; then
    gzip -9n "$STAGE_DIR/usr/share/man/man1/ttyphon.1"
fi

# Debian copyright file
install -Dm644 LICENSE "$STAGE_DIR/usr/share/doc/ttyphon/copyright"

INSTALLED_KB="$(du -sk "$STAGE_DIR/usr" | awk '{print $1}')"

cat > "$STAGE_DIR/DEBIAN/control" <<EOF
Package: ttyphon
Version: ${VERSION}
Section: x11
Priority: optional
Architecture: ${DPKG_ARCH}
Installed-Size: ${INSTALLED_KB}
Depends: libc6, libgcc-s1, fontconfig
Recommends: libnotify-bin, xdg-utils
Provides: x-terminal-emulator
Maintainer: ttyphon maintainers <monkeyweb-orion@users.noreply.github.com>
Homepage: https://github.com/monkeyweb-orion/ttyphon
Description: Modern Linux terminal emulator in Rust with built-in MCP server
 ttyphon is a Linux terminal emulator built from scratch in Rust with hybrid
 OpenGL GPU and CPU (softbuffer) rendering, cosmic-text typography with
 programming ligatures and grapheme clusters, tabs and resizable splits with
 Pane Zoom, automatic text reflow, modern underlines, Kitty Graphics inline
 images, OSC 133 semantic shell integration, and a built-in Model Context
 Protocol (MCP) server for AI workflows.
EOF

cat > "$STAGE_DIR/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "configure" ]; then
    if command -v update-alternatives >/dev/null 2>&1; then
        update-alternatives --install /usr/bin/x-terminal-emulator x-terminal-emulator /usr/bin/ttyphon 40 \
            --slave /usr/share/man/man1/x-terminal-emulator.1.gz x-terminal-emulator.1.gz /usr/share/man/man1/ttyphon.1.gz || true
    fi
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q /usr/share/applications || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
    fi
fi
EOF

cat > "$STAGE_DIR/DEBIAN/prerm" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = "remove" ]; then
    if command -v update-alternatives >/dev/null 2>&1; then
        update-alternatives --remove x-terminal-emulator /usr/bin/ttyphon || true
    fi
fi
EOF

find "$STAGE_DIR" -type d -exec chmod 0755 {} +
chmod 0644 "$STAGE_DIR/DEBIAN/control"
chmod 0755 "$STAGE_DIR/DEBIAN/postinst" "$STAGE_DIR/DEBIAN/prerm"

dpkg-deb --root-owner-group --build "$STAGE_DIR" "$OUT_DEB"
rm -rf "$STAGE_DIR"

echo "Built Debian package: $OUT_DEB"
dpkg-deb --info "$OUT_DEB"
