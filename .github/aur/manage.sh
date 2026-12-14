#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

case $ACTION in
check | description | keywords | sync) ;;
*) exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
host=aur@aur.archlinux.org
options=(-o BatchMode=yes -o ConnectTimeout=10 -o StrictHostKeyChecking=yes)
if [[ -n ${AUR_KEY_FILE:-} ]]; then
	options+=(-i "$AUR_KEY_FILE" -o IdentitiesOnly=yes -o "UserKnownHostsFile=${AUR_HOST_FILE:?}")
fi
ssh "${options[@]}" "$host" list-repos >"$work/repos"
grep -E '^[[:space:]]*layout-switcher[[:space:]]*$' "$work/repos"
if [[ $ACTION == check ]]; then
	exit 0
fi
if [[ $ACTION == sync || $ACTION == keywords ]]; then
	[[ $KEYWORDS =~ ^[a-z0-9][a-z0-9-]*(\ [a-z0-9][a-z0-9-]*)*$ ]] || {
		echo "Set space-separated keywords in GitHub Topics first." >&2
		exit 1
	}
fi

packages=()
for pkg in layout-switcher layout-switcher-bin; do
	if ! grep -Eq "^[[:space:]]*${pkg}[[:space:]]*$" "$work/repos"; then
		echo "Skipping unmanaged package $pkg"
		continue
	fi
	packages+=("$pkg")
	if [[ $ACTION == sync || $ACTION == description ]]; then
		repo=$work/$pkg
		git clone --branch master --single-branch "ssh://$host/$pkg.git" "$repo"
		bash "$(dirname "$0")/description.sh" "$repo"
		git -C "$repo" add -- PKGBUILD .SRCINFO
		git -C "$repo" diff --cached --check
		git -C "$repo" diff --cached
	fi
done

for pkg in "${packages[@]}"; do
	repo=$work/$pkg
	if [[ -d $repo ]] && ! git -C "$repo" diff --cached --quiet; then
		if [[ $DRY_RUN == false ]]; then
			git -C "$repo" commit -S -m "Update $pkg description"
			git -C "$repo" push origin HEAD:master
		fi
	fi
	if [[ $ACTION == sync || $ACTION == keywords ]]; then
		echo "$pkg keywords: $KEYWORDS"
		if [[ $DRY_RUN == false ]]; then
			ssh "${options[@]}" "$host" "set-keywords $pkg $KEYWORDS"
		fi
	fi
done
