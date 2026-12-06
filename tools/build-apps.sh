#!/bin/sh
# Builds the apps in apps/ (Rust, no_std) to WebAssembly and puts the ones the
# kernel carries into kernel/src/apps/. The .wasm files there are committed, so
# building the kernel and `make check` need no WebAssembly toolchain; run this
# after changing an app (needs: rustup target add wasm32-unknown-unknown).
#
#   tools/build-apps.sh            build all, refresh kernel/src/apps/
#   tools/build-apps.sh NAME       also say where NAME.wasm is, to copy to a
#                                  machine's /apps folder (file server, wget)
set -eu
cd "$(dirname "$0")/.."
(cd apps && cargo build --release --quiet)
out=apps/target/wasm32-unknown-unknown/release
for app in hello primes guess mandel todo life tasks paint memo planets; do
    cmp -s "$out/$app.wasm" "kernel/src/apps/$app.wasm" || cp "$out/$app.wasm" "kernel/src/apps/$app.wasm"
done
ls -l kernel/src/apps/*.wasm
[ $# -eq 0 ] || echo "$out/$1.wasm"
