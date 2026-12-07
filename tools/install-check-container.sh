#!/bin/sh
# Runs tools/install-check.sh in a fresh Linux container of <image>, as a new user who has only
# what a desktop install has: curl, tar, xz and bash, added first when the image lacks them.
#
#     sh tools/install-check-container.sh ubuntu:24.04 target/distrib
#
# The image's architecture is the machine's own: run it on an arm64 machine for arm64.
set -eu

if [ $# -ne 2 ]; then
    echo "usage: sh tools/install-check-container.sh <image> <artifacts>" >&2
    exit 2
fi
image=$1
artifacts=$(cd "$2" && pwd)
tools=$(cd "$(dirname "$0")" && pwd)

docker run --rm -v "$artifacts:/artifacts:ro" -v "$tools:/tools:ro" "$image" sh -euc '
    if command -v apt-get >/dev/null; then
        apt-get update -qq
        DEBIAN_FRONTEND=noninteractive apt-get install -qq -y curl xz-utils bash ca-certificates >/dev/null
    elif command -v dnf >/dev/null; then
        dnf install -q -y curl tar xz bash shadow-utils util-linux >/dev/null
    fi
    useradd -m human
    su - human -c "sh /tools/install-check.sh /artifacts"
'
