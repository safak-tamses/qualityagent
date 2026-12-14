#!/usr/bin/env bash
# Debian paketi: qualityagent, qa-hook ve qualityagent-control-plane ikililerini /usr/bin altına koyar.
#
#   scripts/package-deb.sh <sürüm> <deb-mimarisi> <ikili-dizini> <çıktı-dizini>
#   scripts/package-deb.sh 1.2.0 amd64 target/x86_64-unknown-linux-gnu/release dist
#
# Yalnızca dpkg-deb gerekir (Debian/Ubuntu'da yüklü gelir).
set -euo pipefail
version="${1:?version}"; arch="${2:?arch}"; bindir="${3:?bin dir}"; out="${4:?out dir}"
version="${version#v}"
root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT
install -d "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/doc/qualityagent"
for b in qualityagent qa-hook qualityagent-control-plane; do
  install -m 0755 "$bindir/$b" "$root/usr/bin/$b"
done
here="$(cd "$(dirname "$0")/.." && pwd)"
install -m 0644 "$here/README.en.md" "$root/usr/share/doc/qualityagent/README.md"
size="$(du -sk "$root/usr" | cut -f1)"
cat > "$root/DEBIAN/control" <<CONTROL
Package: qualityagent
Version: $version
Section: devel
Priority: optional
Architecture: $arch
Installed-Size: $size
Depends: git
Recommends: bubblewrap
Maintainer: QualityAgent <noreply@users.noreply.github.com>
Homepage: https://github.com/safak-tamses/qualityagent
Description: Deterministic quality gate for AI coding agents
 Blocks agent-written changes that introduce new issues, sends the findings
 back to the same agent and promotes the change only after the gate passes.
CONTROL
mkdir -p "$out"
dpkg-deb --root-owner-group --build "$root" "$out/qualityagent_${version}_${arch}.deb"
echo "$out/qualityagent_${version}_${arch}.deb"
