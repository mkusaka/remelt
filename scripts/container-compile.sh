#!/usr/bin/env bash
# Linux x86-64, local Docker daemon, Debian-style merged system directories.
set -euo pipefail
if (( $# < 2 )); then
    echo 'Usage: bash scripts/container-compile.sh check|emit|run|verify|verify-c INPUT [FUNCTION [ARGS...]]' >&2
    exit 2
fi
mode=$1
input=$2
shift 2
case "$mode" in
    run|verify|verify-c) (( $# >= 1 )) || exit 2 ;;
    check|emit) (( $# == 0 )) || exit 2 ;;
    *) exit 2 ;;
esac
case "$input" in
    *.ll) ext=ll ;;
    *.bc) ext=bc ;;
    *.c) ext=c ;;
    *.cc|*.cpp|*.cxx) ext=cpp ;;
    *) exit 2 ;;
esac
[[ -f "$input" && -r "$input" ]] || exit 2
limit=8388608
(( $(stat -Lc %s -- "$input") <= limit )) || exit 2
root=$(cd "$(dirname "$0")/.." && pwd -P)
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
head -c "$((limit+1))" -- "$input" > "$work/input"
(( $(stat -c %s "$work/input") <= limit )) || exit 2
chmod 0444 "$work/input"
mkdir -p "$work/root"/{tools,usr,work,rust/bin}
for name in lib lib64 bin; do
    ln -s "usr/$name" "$work/root/$name"
done
install -m 0555 "${REMELT:-$root/target/release/remelt}" "$work/root/remelt"
version=${LLVM_VERSION:-19}
[[ $version =~ ^(18|19|20)$ ]] || exit 2
for name in clang llvm-dis; do
    tool=/usr/lib/llvm-$version/bin/$name
    [[ -x $tool ]] || { echo "Missing LLVM $version tool $name" >&2; exit 2; }
    ln -s "$tool" "$work/root/tools/$name"
done
ln -s "$(readlink -f /usr/bin/gcc)" "$work/root/tools/cc"
sysroot=$(rustc --print sysroot)
install -m 0555 "$sysroot/bin/rustc" "$work/root/rust/bin/rustc"
# Mount only system tool directories. No checkout, home, configuration or daemon socket.
mounts=()
for dir in /usr/bin /usr/lib /usr/lib64 /usr/libexec /usr/include; do
    [[ -d $dir ]] || exit 2
    mounts+=(--mount "type=bind,src=$dir,dst=$dir,readonly,bind-propagation=rprivate,bind-recursive=readonly")
done
if [[ $mode == verify-c ]]; then
    install -m 0444 "$root/scripts/verify-c-call.py" "$work/root/tools/verify-c-call.py"
fi
cat >"$work/root/tools/launch" <<'SH'
set -eu
mode=$1
input=$2
shift 2
if [ "$input" = /input.c ]; then
    clang -O1 -S -emit-llvm /input.c -o /work/module.ll
    input=/work/module.ll
elif [ "$input" = /input.cpp ]; then
    clang -x c++ -std=c++17 -O1 -S -emit-llvm /input.cpp -o /work/module.ll
    input=/work/module.ll
fi
case "$mode" in
    check|emit) exec /remelt "$mode" "$input" --opt ;;
    verify-c) exec /usr/bin/python3 -I -B /tools/verify-c-call.py /remelt "$input" "$@" ;;
    run|verify) exec /remelt "$mode" "$input" --opt --fuel 1000000 -- "$@" ;;
esac
SH
chmod 0444 "$work/root/tools/launch"
image=$(tar -C "$work/root" -cf - . | docker import -)
timeout --kill-after=5s 240s docker run --cidfile "$work/cid" --rm --pull never \
    --user 65534:65534 --network none --read-only --cap-drop ALL \
    --security-opt no-new-privileges --pids-limit 128 --cpus 2 \
    --memory 3g --memory-swap 3g --ulimit cpu=200:200 --ulimit core=0:0 \
    --ulimit nofile=512:512 --ulimit fsize=134217728:134217728 \
    --tmpfs /work:rw,exec,nosuid,nodev,size=512m,mode=1777 --workdir /work \
    "${mounts[@]}" --mount "type=bind,src=$sysroot/lib,dst=/rust/lib,readonly,bind-propagation=rprivate,bind-recursive=readonly" \
    --mount "type=bind,src=$work/input,dst=/input.$ext,readonly" \
    "$image" /usr/bin/env -i PATH=/tools:/rust/bin:/usr/bin TMPDIR=/work HOME=/work \
    /bin/sh /tools/launch "$mode" "/input.$ext" "$@"
