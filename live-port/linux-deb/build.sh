#!/bin/bash
# Package the unchanged, checksum-pinned Studio RC4 for Ubuntu Desktop 24.04.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
output="${1:?Specify the output directory}"
mkdir -p "$output"
output=$(realpath "$output")
name=VoiceFollowing-1.1.0-RC4-Linux-amd64.deb
tmp=$(mktemp -d "$output/.pack-XXXXXXXX")
trap 'if [[ "$tmp" == "$output"/.pack-???????? ]]; then rm -rf -- "$tmp"; fi' EXIT
pkg="$tmp/root"
mkdir -p "$pkg/DEBIAN" "$pkg/usr/lib/voicefollowing" "$pkg/usr/share/doc/voicefollowing"
payload="$pkg/usr/lib/voicefollowing/studio.tar.gz"
if [[ -n "${2:-}" ]]; then
  cp "$2" "$payload"
else
  curl -fLsS --retry 3 'https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-x86_64.tar.gz' -o "$payload"
fi
echo "d45313728247a16fbde90497d49c8d62c0415d388fa6c15fc1319b6347d27d24  $payload" | sha256sum --check
chmod 644 "$payload"
install -Dm755 "$here/launcher.py" "$pkg/usr/bin/voicefollowing"
install -Dm644 "$here/voicefollowing.desktop" "$pkg/usr/share/applications/voicefollowing.desktop"
install -Dm644 "$here/../../prototypes/vf-portable/favicon.svg" "$pkg/usr/share/icons/hicolor/scalable/apps/voicefollowing.svg"
install -m644 "$here/../../NOTICE.txt" "$pkg/usr/share/doc/voicefollowing/copyright"
install -m644 "$here/../../LICENSE" "$pkg/usr/share/doc/voicefollowing/LICENSE"
install -m644 "$here/README.md" "$pkg/usr/share/doc/voicefollowing/README.md"
desktop-file-validate "$pkg/usr/share/applications/voicefollowing.desktop"
cat > "$pkg/DEBIAN/control" <<EOF
Package: voicefollowing
Version: 1.1.0~rc4-1
Architecture: amd64
Maintainer: HTNZ Lab <225441826+tnzxpool@users.noreply.github.com>
Section: sound
Priority: optional
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Depends: python3 (>= 3.12), ffmpeg, xdg-utils, zenity, ca-certificates, libc6 (>= 2.39), libgcc-s1, libstdc++6, libssl3t64
Homepage: https://htnzlab.it/prodotti/voicefollowing/index.html
Description: VoiceFollowing Studio and LIVE for musicians
 Prepare backing tracks and setlists. Adjust the mix, rehearse with a
 click and follow lyrics and chords on stage. Opens in your web browser
 and keeps your songs and settings on this computer.
EOF
# The payload is already compressed. Fix times and ownership for reproducibility.
export SOURCE_DATE_EPOCH=1798761600
find "$pkg" -exec touch -d "@$SOURCE_DATE_EPOCH" {} +
dpkg-deb -Zgzip -z1 --root-owner-group --build "$pkg" "$output/$name"
(cd "$output" && sha256sum "$name" > "$name.sha256")
