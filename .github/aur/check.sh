#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

version=$1
dist=$(realpath -e "$2")
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
bash .github/aur/prepare.sh "$version" "$dist" "$work/recipes"
tar -C "$work/recipes" -czf "$dist/aur.tar.gz" wayfix wayfix-bin

for pkg in wayfix wayfix-bin; do
	(
		cd "$work/recipes/$pkg"
		SRCDEST=$dist makepkg
		bsdtar -xf "$pkg-$version-1-x86_64.pkg.tar.zst" usr
		grep -Fx 'ExecStart=/usr/bin/wayfix' usr/lib/systemd/user/wayfix.service
		usr/bin/wayfix --version | grep -Fx "wayfix $version"
		printf 'ghbdtn' | usr/bin/wayfix --convert en ru | grep -Fx 'привет'
	)
done
# Nested Sway needs no file capabilities, which Docker can reject at exec time.
install -Dm755 "$(command -v sway)" "$work/bin/sway"
export PATH="$work/bin:$PATH"
for backend in niri sway; do
	timeout 90 python3 tests/wayland.py "$work/recipes/wayfix-bin/usr/bin/wayfix" "$backend" --count 24
done
