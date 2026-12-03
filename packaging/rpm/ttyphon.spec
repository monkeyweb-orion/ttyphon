Name:           ttyphon
Version:        0.2.0
Release:        1%{?dist}
Summary:        Modern Linux terminal emulator in Rust with hybrid GPU/CPU rendering and built-in MCP

License:        MIT
URL:            https://github.com/monkeyweb-orion/ttyphon
Source0:        %{url}/archive/refs/tags/v%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust >= 1.80
BuildRequires:  ncurses
Requires:       fontconfig
Recommends:     libnotify
Recommends:     xdg-utils

%description
ttyphon is a Linux terminal emulator built from scratch in Rust with hybrid
OpenGL GPU and CPU (softbuffer) rendering, cosmic-text typography with
programming ligatures and grapheme clusters, tabs and resizable splits with
Pane Zoom, automatic text reflow, modern underlines, Kitty Graphics inline
images, OSC 133 semantic shell integration, and a built-in Model Context
Protocol (MCP) server for AI workflows.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --release --locked

%install
make install DESTDIR=%{buildroot} PREFIX=%{_prefix}

%files
%license LICENSE
%doc README.md
%{_bindir}/ttyphon
%{_datadir}/applications/ttyphon.desktop
%{_datadir}/icons/hicolor/scalable/apps/ttyphon.svg
%{_datadir}/icons/hicolor/256x256/apps/ttyphon.png
%{_datadir}/icons/hicolor/64x64/apps/ttyphon.png
%{_datadir}/metainfo/io.github.monkeyweb_orion.ttyphon.metainfo.xml
%{_mandir}/man1/ttyphon.1*
%{_datadir}/bash-completion/completions/ttyphon
%{_datadir}/zsh/site-functions/_ttyphon
%{_datadir}/fish/vendor_completions.d/ttyphon.fish
%{_datadir}/terminfo/t/ttyphon

%changelog
* Wed Dec 02 2026 ttyphon maintainers <monkeyweb-orion@users.noreply.github.com> - 0.2.0-1
- Initial Linux distribution package for ttyphon 0.2.0
