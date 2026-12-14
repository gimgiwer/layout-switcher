#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

version=$1
recipes=$2
publish=$(dirname "$0")/publish.sh
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
export GIT_CONFIG_GLOBAL=$work/gitconfig GIT_ALLOW_PROTOCOL=file
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
git config --global user.name gimgiwer
git config --global user.email gimgiwer@gmail.com
git config --global gpg.format ssh
git config --global user.signingkey "$work/key"
printf 'gimgiwer@gmail.com %s\n' "$(cat "$work/key.pub")" >"$work/signers"
git config --global gpg.ssh.allowedSignersFile "$work/signers"

for pkg in layout-switcher layout-switcher-bin; do
	git init -q --bare -b master "$work/$pkg.git"
done
bash "$publish" "$version" "$recipes" "$work"
bash "$publish" "$version" "$recipes" "$work"
for pkg in layout-switcher layout-switcher-bin; do
	repo=$work/$pkg.git
	[[ $(git -C "$repo" rev-list --count master) == 1 ]]
	git -C "$repo" verify-commit master
	for file in PKGBUILD .SRCINFO layout-switcher.install; do
		git -C "$repo" show "master:$file" | cmp - "$recipes/$pkg/$file"
	done
done

if bash "$publish" 0.0.0 "$recipes" "$work" 2>"$work/log"; then
	exit 1
fi
grep -F 'Refusing to downgrade' "$work/log"

description=$(dirname "$0")/description.sh
git clone -q "$work/layout-switcher.git" "$work/preview"
DESCRIPTION="Correct keyboard layout mistakes on Wayland" bash "$description" "$work/preview"
grep -Fx 'pkgdesc="Correct keyboard layout mistakes on Wayland"' "$work/preview/PKGBUILD"
grep -Fx $'\tpkgdesc = Correct keyboard layout mistakes on Wayland' "$work/preview/.SRCINFO"
[[ $(git -C "$work/preview" diff --numstat | grep -c $'^1\t1\t') == 2 ]]
if DESCRIPTION='Text $(id)' bash "$description" "$work/preview"; then
	exit 1
fi
