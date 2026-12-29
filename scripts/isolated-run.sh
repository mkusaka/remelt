#!/usr/bin/env bash
# Linux x86-64 text-only runner. No host tool or bitcode fallback.
set -euo pipefail
if (( $# < 2 )); then
    echo 'Usage: bash scripts/isolated-run.sh MODULE.ll FUNCTION [ARGS...]' >&2
    exit 2
fi
input=$1
shift
if [[ $input != *.ll || ! -f $input || ! -r $input ]]; then
    echo 'Expected readable LLVM assembly' >&2
    exit 2
fi
if (( $(stat -Lc %s -- "$input") > 8388608 )); then
    echo 'Input exceeds the assembly limit' >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd -P)
binary=${REMELT:-"$root/target/release/remelt"}
if [[ ! -x $binary ]]; then
    echo 'Build the release CLI first' >&2
    exit 2
fi
# The shell supplies one regular file. The namespace sees neither the
# source directory nor a toolchain. Only the fixed run subcommand is allowed.
exec timeout --kill-after=2s 15s prlimit --as=536870912 --cpu=10 --core=0 \
    --nofile=64 -- bwrap --die-with-parent --new-session --unshare-all \
    --unshare-user --disable-userns --clearenv --cap-drop ALL \
    --ro-bind /usr/lib /usr/lib --symlink usr/lib /lib \
    --ro-bind /usr/lib64 /usr/lib64 --symlink usr/lib64 /lib64 \
    --ro-bind "$binary" /remelt --ro-bind "$input" /module.ll \
    --chdir / --remount-ro / -- /remelt run /module.ll --fuel 1000000 -- "$@" < /dev/null
