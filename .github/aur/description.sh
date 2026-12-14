#!/usr/bin/env bash
set -Eeuo pipefail
IFS=$'\n\t'

dir=$1
export DESCRIPTION=${DESCRIPTION:?Set a description in GitHub About first}
allowed="^[[:alnum:]][[:alnum:] .,+:/'!?()_-]*$"
if [[ ! $DESCRIPTION =~ $allowed || ${#DESCRIPTION} -gt 80 ]]; then
	echo "Use a short, single-line description (80 characters maximum) without shell syntax." >&2
	exit 1
fi

cd "$dir"
for file in PKGBUILD .SRCINFO; do
	[[ -f $file && ! -L $file ]]
	awk '
		/^pkgdesc=/ { print "pkgdesc=\"" ENVIRON["DESCRIPTION"] "\""; count++; next }
		/^\tpkgdesc = / { print "\tpkgdesc = " ENVIRON["DESCRIPTION"]; count++; next }
		{ print }
		END { if (count != 1) exit 1 }
	' "$file" >"$file.new"
	mv -- "$file.new" "$file"
done
