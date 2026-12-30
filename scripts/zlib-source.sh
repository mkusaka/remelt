#!/usr/bin/env bash
# Source before changing to a scratch directory, then extract there.
if [[ -n ${ZLIB_ARCHIVE:-} ]]; then ZLIB_ARCHIVE=$(realpath "$ZLIB_ARCHIVE"); fi

extract_zlib_source() {
    if [[ -n ${ZLIB_ARCHIVE:-} ]]; then
        cp "$ZLIB_ARCHIVE" source.tar.gz
    else
        curl -fsSL --retry 2 --max-time 60 \
            https://codeload.github.com/madler/zlib/tar.gz/refs/tags/v1.3.1 -o source.tar.gz
    fi
    echo '17e88863f3600672ab49182f217281b6fc4d3c762bde361935e436a95214d05c  source.tar.gz' | sha256sum -c --status || {
        echo 'zlib archive digest mismatch' >&2
        return 1
    }
    tar -xzf source.tar.gz
}
