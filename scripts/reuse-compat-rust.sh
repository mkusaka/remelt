#!/usr/bin/env bash
# Sourced once per compatibility script. All outputs live inside the
# caller's fresh temporary directory. Only self-contained Rust sources
# qualify, so an exact byte comparison includes every compiler input.
compat_modules=()
compat_programs=()

# Keep each table entry and its diagnostic label. Identical modules can
# share a definition in the same Rust crate.
declare_compat_module() {
    local id=$1 previous
    for previous in "${compat_modules[@]}"; do
        if cmp -s "$previous.rs" "$id.rs"; then
            printf 'use %s as %s;\n' "$previous" "$id"
            return
        fi
    done
    compat_modules+=("$id")
    printf 'mod %s;\n' "$id"
}

# Compare the complete source including the driver. Each invocation still
# runs a separate process and produces output for its own native oracle.
run_compat_program() {
    local source=$1 program
    for program in "${compat_programs[@]}"; do
        if cmp -s "$program.rs" "$source"; then
            "./$program"
            return
        fi
    done
    program="program_${#compat_programs[@]}"
    cp "$source" "$program.rs"
    rustc --edition=2024 -O -Funsafe-code -Dwarnings -C link-arg=-fuse-ld=mold "$source" -o "$program"
    compat_programs+=("$program")
    "./$program"
}
