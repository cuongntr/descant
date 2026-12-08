#!/bin/sh
# Installs Descant with the release's shell installer, the one command a user runs, and checks
# the result (FEAT-002 AC-020, D-001 early check 3). Run it on the clean machine itself:
#
#     sh tools/install-check.sh <artifacts>
#
# <artifacts> holds what `dist` built: descant-cli-installer.sh and the archives. The installer
# fetches the archive from there instead of from the GitHub release, which stays a draft until
# the owner publishes it; everything else is what a user's `curl ... | sh` does.
#
# The machine must have no Rust toolchain and no Node, and a HOME of its own: the check refuses
# to run otherwise. It needs only what the installer needs (curl or wget, tar, xz) and bash.
set -eu

if [ $# -ne 1 ]; then
    echo "usage: sh tools/install-check.sh <artifacts>" >&2
    exit 2
fi
artifacts=$(cd "$1" && pwd)

for tool in cargo rustc rustup node npm; do
    if command -v "$tool" >/dev/null 2>&1; then
        echo "not a clean machine: $tool is on PATH ($(command -v "$tool"))" >&2
        exit 1
    fi
done
if [ -e "$HOME/.local/bin/descant" ]; then
    echo "not a clean machine: $HOME/.local/bin/descant exists" >&2
    exit 1
fi

# The one command, as the release notes give it, with the download location swapped.
curl -sSfL "file://$artifacts/descant-cli-installer.sh" |
    INSTALLER_DOWNLOAD_URL="file://$artifacts" sh

# A new login shell finds it, through whatever the installer changed.
installed=$(bash -lc 'command -v descant')
echo "installed at $installed"
bash -lc 'descant --version'

# The binary carries Descant's extension for pi, which it writes out for pi workers (D-008).
if ! grep -q -a "Descant's extension for pi" "$installed"; then
    echo "the installed binary does not contain the pi extension" >&2
    exit 1
fi

# A release binary is built without the daemon's test hooks.
if grep -q -a DESCANT_TEST_ "$installed"; then
    echo "the installed binary contains the daemon's test hooks" >&2
    exit 1
fi
echo "install check passed"
