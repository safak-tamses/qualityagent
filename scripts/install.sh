#!/usr/bin/env bash
# QualityAgent ikililerini derleyip ~/.cargo/bin'e kurar.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo install --locked --path core/apps/qa-daemon
cargo install --locked --path adapters/hooks
cargo install --locked --path tools/qa-spike
echo "Kuruldu: qualityagent, qa-hook, qa-spike"
echo "Sonraki adım: qualityagent doctor"
