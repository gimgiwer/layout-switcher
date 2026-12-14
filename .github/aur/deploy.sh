#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

umask 077
key=$(mktemp)
hosts=$(mktemp)
trap 'rm -f -- "$key" "$hosts"' EXIT
printf '%s\n' "${AUR_SSH_KEY:?Missing AUR SSH key}" >"$key"
unset AUR_SSH_KEY
printf '%s\n' "${AUR_KNOWN_HOSTS:?Missing verified AUR host key}" >"$hosts"
export GIT_SSH_COMMAND="ssh -i $key -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$hosts -o ConnectTimeout=10"
git config --global user.name gimgiwer
git config --global user.email gimgiwer@gmail.com
git config --global gpg.format ssh
git config --global user.signingkey "$key"
DESCRIPTION=$(jq -r '.description // ""' "$RUNNER_TEMP/about.json")
KEYWORDS=$(jq -r '.topics | join(" ")' "$RUNNER_TEMP/about.json")
export DESCRIPTION KEYWORDS
export AUR_KEY_FILE="$key" AUR_HOST_FILE="$hosts"
if [[ $ACTION == release ]]; then
	tar -xzf dist/aur.tar.gz -C dist
	for pkg in wayfix wayfix-bin; do
		bash .github/aur/description.sh "dist/$pkg"
	done
	bash .github/aur/publish.sh "${TAG#v}" dist ssh://aur@aur.archlinux.org
	ACTION=keywords DRY_RUN=false bash .github/aur/manage.sh
else
	bash .github/aur/manage.sh
fi
