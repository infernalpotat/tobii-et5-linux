#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
if (( $# == 0 )); then
    cargo build --manifest-path companion/Cargo.toml --locked --offline
    exec companion/target/debug/et5-companion
elif [[ $# == 1 && $1 == --live-dp2 ]]; then
    exec bash probe.sh --companion-dp2
else
    echo 'Usage: bash companion.sh [--live-dp2]' >&2
    exit 2
fi
