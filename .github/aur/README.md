# AUR packages

Each pull request and push to master builds all three Arch packages. CI runs the packaged binary in a GTK text field on nested niri and Sway sessions. The publication test uses disposable local Git repositories and a temporary signing key.

A version tag must match Cargo.toml and have release notes under `.github/releases/`. For a tag build, CI calculates the source checksum from the GitHub tag archive and the binary checksums from the two release archives. It saves the tested recipes and their `.SRCINFO` files in the workflow artifact. Only the two binary archives go on the release page.

## Before the first release

1. Check that the AUR account maintains `wayfix` and can create or update `wayfix-bin`.
2. Create a GitHub environment named `aur`. Restrict it to the master branch and release tags matching `v*.*.*` and require maintainer approval before it can use the SSH key.
3. Register a dedicated SSH public key on the AUR account. Store its private key as the environment secret `AUR_SSH_KEY`. The runner uses it for SSH and commit signatures. Keep personal SSH keys out of Actions.
4. Set the environment variable `AUR_KNOWN_HOSTS` to a verified OpenSSH known_hosts entry for `aur.archlinux.org`. Check the fingerprint against Arch’s published host keys before saving it.

## Recovery

Once GitHub publishes the release, the AUR job prepares both commits before pushing either one. Each push updates a separate repository. If one fails, fix the cause and rerun the failed job while the artifact is available. The script skips identical packages and stops on a downgrade or different metadata for an existing version. Inspect the AUR history before resolving a conflict.

## Manage AUR from GitHub

Edit the repository description and topics under **About**. Open **Actions → Manage AUR → Run workflow**, select `master` and choose an action.

| Action | What it does |
| --- | --- |
| `check` | Tests the SSH key and checks that the account manages `wayfix`. |
| `description` | Copies the GitHub description into PKGBUILD and .SRCINFO without changing the package version. |
| `keywords` | Replaces the AUR keywords with the repository topics. |
| `sync` | Updates both fields for each package the account maintains. |
| `release` | Updates the two stable packages from the latest published release, starting with v2.5.0. |

Preview is on by default. Clear it to write changes. Approve the `aur` deployment when GitHub prompts you. Even a preview needs SSH access to read the current package metadata. The release preview uses temporary local repositories and needs no SSH key.

Keep the description on one line, up to 80 characters. Empty topics cannot erase existing keywords. A release uses the current description and topics. Running this menu never creates a GitHub release or a tag.

## Development builds

`wayfix-git` follows `master`. Makepkg derives its version from the latest tag, commit count and short hash. CI builds the commit under review and checks the package version against its hash. The description, keywords and sync actions include this package. Publishing a stable release leaves its version alone.

When dependencies or installation steps change, update `PKGBUILD-git.in` and the AUR recipe together. Run `makepkg` in the AUR checkout before regenerating `.SRCINFO` so the version reflects the tested commit.
