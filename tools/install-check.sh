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

# A release binary is built without the daemon's and setup's test hooks.
for hook in DESCANT_TEST_ DESCANT_CRASH_AFTER DESCANT_AGENT_WRITES DESCANT_LISTING_HOLD \
    DESCANT_AGENT_SETS_SERVER; do
    if grep -q -a "$hook" "$installed"; then
        echo "the installed binary contains the test hook $hook" >&2
        exit 1
    fi
done

# Setup's text for each agent (FEAT-003 AC-008), from the installed binary, for homes of its
# own of Claude Code, Codex and pi; without --yes it changes nothing. Stand-ins `claude`,
# `codex` and `pi` are on PATH, which a listing never runs.
home=$(mktemp -d)
mkdir -p "$home/.claude" "$home/.codex" "$home/.pi/agent" "$home/bin"
for agent in claude codex pi; do
    printf '#!/bin/sh\nexit 1\n' > "$home/bin/$agent"
    chmod 755 "$home/bin/$agent"
done
said=$(HOME="$home" PATH="$home/bin:$PATH" DESCANT_STATE_DIR="$home/state" \
    env -u CLAUDE_CONFIG_DIR -u CODEX_HOME -u PI_CODING_AGENT_DIR "$installed" setup)
for statement in \
    "Descant runs as your user" \
    "Isolation level \`none\` prevents nothing" \
    "Setup installs code into Claude Code" \
    "Setup installs code into Codex" \
    "Setup installs code into pi" \
    "Codex runs these hooks only once trusted" \
    "protect nothing from your own processes" \
    "Mail to your session is read by it as input" \
    "also in turns a wake starts with no one present" \
    "Descant does not filter mail" \
    "Nothing was changed"; do
    if ! printf '%s' "$said" | grep -q -F "$statement"; then
        echo "setup's text lacks: $statement" >&2
        printf '%s\n' "$said" >&2
        exit 1
    fi
done
if [ -e "$home/state" ] || [ -e "$home/.claude/settings.json" ] || [ -e "$home/.claude.json" ] ||
    [ -e "$home/.codex/hooks.json" ] || [ -e "$home/.codex/config.toml" ] ||
    [ -e "$home/.pi/agent/extensions" ]; then
    echo "setup without --yes changed a file" >&2
    exit 1
fi
rm -rf "$home"
echo "install check passed"
