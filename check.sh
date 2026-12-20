#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
for script in check.sh probe.sh companion.sh companion/check-launcher.sh companion/install-kde.sh \
              companion/kde/launch.sh companion/check-kde.sh wine/build.sh wine/test.sh; do
    bash -n "$script"
done
bash companion/check-launcher.sh
bash companion/check-kde.sh
cargo fmt --check
clang-format --dry-run --Werror wine/*.c wine/*.h
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
(
    cd companion
    cargo fmt --check
    cargo clippy --locked --offline --all-targets -- -D warnings
    cargo test --locked --offline
    cargo build --locked --offline
)
cargo run --locked --offline --release -- demo
bash wine/test.sh
