%global debug_package %{nil}

%{!?pkg_version:%global pkg_version 0.5.0}
%{!?pkg_release:%global pkg_release 1}

Name:           citrus
Version:        %{pkg_version}
Release:        %{pkg_release}%{?dist}
Summary:        QQ Music desktop player built with GTK4 and libadwaita

License:        GPL-3.0-or-later
URL:            https://github.com/qiyuezzz/Citrus

Requires:       gtk4 >= 4.14
Requires:       libadwaita >= 1.5
Requires:       webkitgtk6.0
Requires:       hicolor-icon-theme
Requires:       gstreamer1-plugins-good
Requires:       gstreamer1-plugins-bad-free
Recommends:     gstreamer1-plugin-libav
Recommends:     gstreamer1-plugins-ugly-free

%description
QQ Music desktop player built with Rust, GTK4, libadwaita and WebKitGTK.
Supports searching songs and playlists, official QQ OAuth and QR login,
synced lyrics, MPRIS desktop controls, and cover art blur themes.

%install
install -Dm755 "%{project_root}/target/release/citrus" "%{buildroot}%{_bindir}/citrus"
install -Dm644 "%{project_root}/data/io.github.qiyuezzz.Citrus.desktop" "%{buildroot}%{_datadir}/applications/io.github.qiyuezzz.Citrus.desktop"
install -Dm644 "%{project_root}/data/io.github.qiyuezzz.Citrus.metainfo.xml" "%{buildroot}%{_datadir}/metainfo/io.github.qiyuezzz.Citrus.metainfo.xml"
install -Dm644 "%{project_root}/data/icons/hicolor/scalable/apps/io.github.qiyuezzz.Citrus.svg" "%{buildroot}%{_datadir}/icons/hicolor/scalable/apps/io.github.qiyuezzz.Citrus.svg"
install -Dm644 "%{project_root}/data/icons/hicolor/symbolic/apps/io.github.qiyuezzz.Citrus-symbolic.svg" "%{buildroot}%{_datadir}/icons/hicolor/symbolic/apps/io.github.qiyuezzz.Citrus-symbolic.svg"
install -Dm644 "%{project_root}/LICENSE" "%{buildroot}%{_datadir}/licenses/citrus/LICENSE"

%check
if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "%{buildroot}%{_datadir}/applications/io.github.qiyuezzz.Citrus.desktop"
fi
if command -v appstreamcli >/dev/null 2>&1; then
    appstreamcli validate --no-net "%{buildroot}%{_datadir}/metainfo/io.github.qiyuezzz.Citrus.metainfo.xml"
fi

%files
%attr(0755, root, root) %{_bindir}/citrus
%attr(0644, root, root) %{_datadir}/applications/io.github.qiyuezzz.Citrus.desktop
%attr(0644, root, root) %{_datadir}/metainfo/io.github.qiyuezzz.Citrus.metainfo.xml
%attr(0644, root, root) %{_datadir}/icons/hicolor/scalable/apps/io.github.qiyuezzz.Citrus.svg
%attr(0644, root, root) %{_datadir}/icons/hicolor/symbolic/apps/io.github.qiyuezzz.Citrus-symbolic.svg
%license %attr(0644, root, root) %{_datadir}/licenses/citrus/LICENSE
