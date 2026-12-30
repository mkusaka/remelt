#!/usr/bin/env bash
# Sourced by compatibility clients in an isolated build directory.
run_comparisons() {
local mode source_file
local -a args flags
for mode in "${modes[@]}"; do
source_file="probe${mode//-/}.rs"
args=()
if [[ $mode == --interpret ]]; then
    args=(--extern "remelt=$library")
    cat > "$source_file" <<'RS'
#![forbid(unsafe_code)]
fn main() {
    let mut m = remelt::parser::parse(&std::fs::read_to_string("linked.ll").unwrap()).unwrap();
    for optimized in [false, true] {
        if optimized {
            remelt::opt::promote(&mut m);
            remelt::opt::narrow_unsigned(&mut m);
            remelt::opt::fold(&mut m);
        }
        compare(|name, data, args, fuel| remelt::interpreter::run_with_buffer(&m, name, data, args, fuel));
    }
}
RS
else
    if [[ $mode == --opt ]]; then args=(--opt); fi
    "$remelt" emit linked.ll "${args[@]}" -o "$source_file"
    echo 'fn main() { compare(run_with_buffer); }' >> "$source_file"
    args=()
fi
cat compare.rs >> "$source_file"
flags=(--edition=2024 -Dwarnings -C link-arg=-fuse-ld=mold)
if [[ ${REMELT_LOW_MEMORY:-0} == 1 && $mode != --interpret ]]; then
    # Release compiler memory before running the linker on large translations.
    flags+=(-Cpanic=abort -Clink-arg=-Wl,--threads=1)
    rustc -Zno-link -Zunstable-options -Zthreads=1 --jobs-backend=1 \
        -Zmir-opt-level=0 -Zmir-strip-debuginfo=all-locals \
        -Ccodegen-units=128 -Cembed-bitcode=no "${flags[@]}" "$source_file" -o probe
    rustc -Zlink-only "${flags[@]}" probe.rlink -o probe
    rm -f probe.rlink
else
    rustc "${flags[@]}" "${args[@]}" "$source_file" -o probe
fi
./probe
done
}
