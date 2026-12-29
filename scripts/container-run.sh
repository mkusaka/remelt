#!/usr/bin/env bash
# Build a minimal offline image containing the trusted CLI and its system libraries.
set -euo pipefail
if (( $# < 2 )) || [[ $1 != *.ll || ! -f $1 || ! -r $1 ]]; then
    echo 'Usage: bash scripts/container-run.sh MODULE.ll FUNCTION [ARGS...]' >&2
    exit 2
fi
input=$1
shift
if (( $(stat -Lc %s -- "$input") > 8388608 )); then
    echo 'Input exceeds the assembly limit' >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd -P)
binary=${REMELT:-"$root/target/release/remelt"}
work=$(mktemp -d)
image=
cleanup() {
    if [[ -s "$work/cid" ]]; then
        docker rm -f "$(cat "$work/cid")" >/dev/null 2>&1 || true
    fi
    if [[ -n $image ]]; then docker image rm "$image" >/dev/null 2>&1 || true; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
mkdir -p "$work/root/lib64" "$work/root/lib/x86_64-linux-gnu"
install -m 0555 "$binary" "$work/root/remelt"
install -m 0555 /lib64/ld-linux-x86-64.so.2 "$work/root/lib64/"
for lib in libc.so.6 libm.so.6 libgcc_s.so.1; do
    install -m 0555 "/lib/x86_64-linux-gnu/$lib" "$work/root/lib/x86_64-linux-gnu/"
done
# Keep the module outside image layers. Bind a private, read-only snapshot.
head -c 8388609 -- "$input" > "$work/input.ll"
if (( $(stat -c %s "$work/input.ll") > 8388608 )); then exit 2; fi
chmod 0444 "$work/input.ll"
image=$(tar -C "$work/root" -cf - . | docker import -)
timeout --kill-after=3s 20s docker run --cidfile "$work/cid" --rm --pull never \
    --network none --read-only --user 65534:65534 --cap-drop ALL \
    --security-opt no-new-privileges --pids-limit 8 --memory 512m --memory-swap 512m \
    --ulimit cpu=10:10 --ulimit core=0:0 --ulimit nofile=64:64 \
    --mount "type=bind,src=$work/input.ll,dst=/input.ll,readonly" \
    "$image" /remelt run /input.ll --fuel 1000000 -- "$@"
