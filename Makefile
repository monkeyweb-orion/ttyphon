PREFIX ?= /usr/local
DESTDIR ?=
VERSION := $(shell sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
ARCH := $(shell uname -m)
BIN := target/release/ttyphon

.PHONY: build install install-user uninstall uninstall-user deb appimage tarball check-packaging clean-dist

build:
	cargo build --release

install: build
	install -Dm755 $(BIN) "$(DESTDIR)$(PREFIX)/bin/ttyphon"
	install -Dm644 packaging/linux/ttyphon.desktop "$(DESTDIR)$(PREFIX)/share/applications/ttyphon.desktop"
	install -Dm644 packaging/linux/ttyphon.svg "$(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/ttyphon.svg"
	install -Dm644 packaging/linux/ttyphon.png "$(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/ttyphon.png"
	install -Dm644 packaging/linux/ttyphon-64.png "$(DESTDIR)$(PREFIX)/share/icons/hicolor/64x64/apps/ttyphon.png"
	install -Dm644 packaging/linux/io.github.monkeyweb_orion.ttyphon.metainfo.xml "$(DESTDIR)$(PREFIX)/share/metainfo/io.github.monkeyweb_orion.ttyphon.metainfo.xml"
	install -Dm644 packaging/linux/ttyphon.1 "$(DESTDIR)$(PREFIX)/share/man/man1/ttyphon.1"
	install -Dm644 packaging/completions/ttyphon.bash "$(DESTDIR)$(PREFIX)/share/bash-completion/completions/ttyphon"
	install -Dm644 packaging/completions/_ttyphon "$(DESTDIR)$(PREFIX)/share/zsh/site-functions/_ttyphon"
	install -Dm644 packaging/completions/ttyphon.fish "$(DESTDIR)$(PREFIX)/share/fish/vendor_completions.d/ttyphon.fish"
	install -Dm644 LICENSE "$(DESTDIR)$(PREFIX)/share/licenses/ttyphon/LICENSE"
	@if command -v tic >/dev/null 2>&1; then \
		mkdir -p "$(DESTDIR)$(PREFIX)/share/terminfo"; \
		tic -xe ttyphon -o "$(DESTDIR)$(PREFIX)/share/terminfo" packaging/linux/ttyphon.terminfo; \
	fi

install-user:
	$(MAKE) install PREFIX="$(HOME)/.local"
	@if command -v update-desktop-database >/dev/null 2>&1; then \
		update-desktop-database "$(HOME)/.local/share/applications" 2>/dev/null || true; \
	fi
	@if command -v gtk-update-icon-cache >/dev/null 2>&1; then \
		gtk-update-icon-cache -q -t -f "$(HOME)/.local/share/icons/hicolor" 2>/dev/null || true; \
	fi

uninstall:
	rm -f "$(DESTDIR)$(PREFIX)/bin/ttyphon"
	rm -f "$(DESTDIR)$(PREFIX)/share/applications/ttyphon.desktop"
	rm -f "$(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/ttyphon.svg"
	rm -f "$(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/ttyphon.png"
	rm -f "$(DESTDIR)$(PREFIX)/share/icons/hicolor/64x64/apps/ttyphon.png"
	rm -f "$(DESTDIR)$(PREFIX)/share/metainfo/io.github.monkeyweb_orion.ttyphon.metainfo.xml"
	rm -f "$(DESTDIR)$(PREFIX)/share/man/man1/ttyphon.1"
	rm -f "$(DESTDIR)$(PREFIX)/share/bash-completion/completions/ttyphon"
	rm -f "$(DESTDIR)$(PREFIX)/share/zsh/site-functions/_ttyphon"
	rm -f "$(DESTDIR)$(PREFIX)/share/fish/vendor_completions.d/ttyphon.fish"
	rm -f "$(DESTDIR)$(PREFIX)/share/licenses/ttyphon/LICENSE"
	rm -f "$(DESTDIR)$(PREFIX)/share/terminfo/t/ttyphon"

uninstall-user:
	$(MAKE) uninstall PREFIX="$(HOME)/.local"

check-packaging:
	desktop-file-validate packaging/linux/ttyphon.desktop
	appstreamcli validate --no-net packaging/linux/io.github.monkeyweb_orion.ttyphon.metainfo.xml
	@TMPDIR=$$(mktemp -d); trap 'rm -rf "$$TMPDIR"' EXIT; tic -xe ttyphon -o "$$TMPDIR" packaging/linux/ttyphon.terminfo && test -f "$$TMPDIR/t/ttyphon"
	@echo "All Linux desktop, AppStream, and terminfo assets validated successfully."

deb: build
	bash packaging/deb/build-deb.sh

appimage: build
	bash packaging/appimage/build-appimage.sh

tarball: build
	@mkdir -p dist
	@STAGE="dist/ttyphon-$(VERSION)-linux-$(ARCH)"; \
	rm -rf "$$STAGE"; \
	$(MAKE) install DESTDIR="$$PWD/$$STAGE" PREFIX=/usr; \
	tar -C dist -czf "dist/ttyphon-$(VERSION)-linux-$(ARCH).tar.gz" "ttyphon-$(VERSION)-linux-$(ARCH)"; \
	rm -rf "$$STAGE"; \
	echo "Created dist/ttyphon-$(VERSION)-linux-$(ARCH).tar.gz"

clean-dist:
	rm -rf dist
