#!/usr/bin/env bash
# Fetch and authenticate the exact compiler-rt input for both parity checks.
set -euo pipefail
cat > manifest <<'EOF'
ec5175561075845b7b16a92ad5ecdfd42a284de2736dd07e4ca7011b75c37709  int_endianness.h
b31130f10484636895daa13b91b63d47ea82b45547f29e4dd136b48a67854d30  int_lib.h
b4b768e1b2251df4c0161b4c1f120417500ff4883b7008120104d042eeb2151f  int_types.h
63d06198ab720a75c20bfd84be895c2746581b129168bae6201e7384bbb0473b  int_util.h
a41f4394c711c949d64c408de6b9e8d34836faf9f1fc624a861df3194e256be5  paritysi2.c
EOF
while read -r _ file; do
    if [[ -n ${BUILTINS_DIR:-} ]]; then
        cp "$BUILTINS_DIR/$file" "$file"
    else
        curl -fsSL --retry 2 --max-time 60 \
            "https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-19.1.7/compiler-rt/lib/builtins/$file" -o "$file"
    fi
done < manifest
sha256sum --check --status manifest
