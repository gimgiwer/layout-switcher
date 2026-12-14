#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

version=$1
dist=$(realpath -e "$2")
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
bash .github/aur/prepare.sh "$version" "$dist" "$work/recipes"
tar -C "$work/recipes" -czf "$dist/aur.tar.gz" wayfix wayfix-bin

# Build the reviewed commit even when a pull request differs from master.
head=$(git rev-parse HEAD)
mkdir -p "$work/recipes/wayfix-git" "$work/git"
git init --bare -b master "$work/git/wayfix"
git -C "$work/git/wayfix" fetch --tags "$PWD" HEAD:refs/heads/master
sed 's/@VERSION@/0/' .github/aur/PKGBUILD-git.in >"$work/recipes/wayfix-git/PKGBUILD"
cp .github/aur/wayfix.install "$work/recipes/wayfix-git/"

for pkg in wayfix wayfix-bin wayfix-git; do
	(
		cd "$work/recipes/$pkg"
		pkgver=$version
		if [[ $pkg == wayfix-git ]]; then
			SRCDEST=$work/git makepkg --holdver
			pkgver=$(awk -F= '$1 == "pkgver" {print $2}' PKGBUILD)
			[[ $pkgver == *.r[0-9]*.g"${head:0:7}"* ]]
		else
			SRCDEST=$dist makepkg
		fi
		bsdtar -xf "$pkg-$pkgver-1-x86_64.pkg.tar.zst" usr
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
