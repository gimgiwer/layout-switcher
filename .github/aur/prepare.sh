#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

version=$1
dist=$(realpath -e "$2")
out=$3
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
templates=$(dirname "$0")
digest() {
	sha256sum <"$dist/$1.tar.gz" | cut -d ' ' -f 1
}

source_hash=$(digest "layout-switcher-$version")
x86=$(digest "layout-switcher-v$version-x86_64-unknown-linux-musl")
arm=$(digest "layout-switcher-v$version-aarch64-unknown-linux-musl")

for suffix in '' -bin; do
	dir=$out/layout-switcher$suffix
	mkdir -p "$dir"
	cp "$templates/layout-switcher.install" "$dir/"
	sed -e "s/@VERSION@/$version/g" -e "s/@SOURCE@/$source_hash/g" \
		-e "s/@X86@/$x86/g" -e "s/@ARM@/$arm/g" \
		"$templates/PKGBUILD$suffix.in" >"$dir/PKGBUILD"
	(
		cd "$dir"
		makepkg --printsrcinfo >.SRCINFO
		SRCDEST=$dist makepkg --verifysource
	)
done
