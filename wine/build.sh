#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
mkdir -p target
for app in adapter check; do
    clang -target x86_64-w64-windows-gnu -std=c17 -O2 -Wall -Wextra -Werror \
      -isystem /usr/include/wine/windows -isystem /usr/include/wine/msvcrt \
      -fuse-ld=lld -nostdlib -Wl,-e,entry -Wl,--subsystem,console \
      -L/usr/lib/wine/x86_64-windows "wine/$app.c" -lkernel32 -luser32 -lmsvcrt -lws2_32 \
      -o "target/et5-$app.exe"
done
