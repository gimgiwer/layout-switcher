#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

version=$1
recipes=$(realpath -e "$2")
remote=$3
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
pending=()

for pkg in layout-switcher layout-switcher-bin; do
	repo=$work/$pkg
	previous=
	git -c init.defaultBranch=master clone --single-branch "$remote/$pkg.git" "$repo"
	if [[ -f $repo/.SRCINFO ]]; then
		previous=$(awk '$1 == "pkgver" {print $3}' "$repo/.SRCINFO")
		[[ $previous =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
		if [[ $previous != "$version" && $(printf '%s\n' "$previous" "$version" | sort -V | tail -1) != "$version" ]]; then
			echo "Refusing to downgrade $pkg from $previous to $version" >&2
			exit 1
		fi
	fi
	grep -Fxq "pkgbase = $pkg" "$recipes/$pkg/.SRCINFO"
	grep -Eq "^[[:space:]]+pkgver = ${version//./[.]}$" "$recipes/$pkg/.SRCINFO"
	cp "$recipes/$pkg"/{PKGBUILD,.SRCINFO,layout-switcher.install} "$repo/"
	git -C "$repo" add -- PKGBUILD .SRCINFO layout-switcher.install
	if git -C "$repo" diff --cached --quiet; then
		continue
	fi
	if [[ ${previous:-} == "$version" ]]; then
		echo "$pkg already has different metadata for $version" >&2
		exit 1
	fi
	git -C "$repo" diff --cached --check
	git -C "$repo" commit -S -m "Update $pkg to $version"
	pending+=("$repo")
done

for repo in "${pending[@]}"; do
	git -C "$repo" push origin HEAD:master
done
