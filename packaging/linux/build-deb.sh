#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."
version=${1:?Provide the package version}
package_version=${version/-/\~}
package=$(mktemp -d)
trap 'rm -rf -- "$package"' EXIT

install -Dm755 target/release/gitstore "$package/usr/bin/gitstore"
install -Dm644 packaging/linux/gitstore.desktop "$package/usr/share/applications/gitstore.desktop"
install -Dm644 assets/gitstore.png "$package/usr/share/pixmaps/gitstore.png"
install -Dm644 dist/THIRD-PARTY-NOTICES.txt "$package/usr/share/doc/gitstore/copyright"
mkdir -p "$package/DEBIAN"
cat > "$package/DEBIAN/control" <<EOF
Package: gitstore
Version: $package_version
Section: devel
Priority: optional
Architecture: amd64
Maintainer: FelipeDanielH <26679582+FelipeDanielH@users.noreply.github.com>
Depends: libc6 (>= 2.39), libgcc-s1, libegl1, libgl1, libgl1-mesa-dri, libglx0, libwayland-client0, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon0, libxkbcommon-x11-0, git, gh, xdg-utils
Homepage: https://github.com/FelipeDanielH/gitstore
Description: Local launcher for GitHub repositories
 Clone, update and launch your GitHub projects from a desktop library.
EOF

desktop-file-validate "$package/usr/share/applications/gitstore.desktop"
dpkg-deb --root-owner-group --build "$package" "dist/gitstore_${version}_amd64.deb"
