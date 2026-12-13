#!/usr/bin/env bash
# QualityAgent ikililerini derleyip ~/.cargo/bin'e kurar.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo install --locked --path core/apps/qa-daemon
cargo install --locked --path adapters/hooks
cargo install --locked --path tools/qa-spike
echo "Kuruldu: qualityagent, qa-hook, qa-spike"
# SonarQube MCP Server jar'ı (SHA-256 doğrulamalı) ve doğrulayıcı kontrolleri.
# Ağ erişimi olmayan ortamlarda QUALITYAGENT_SKIP_SETUP=1 ile atlanabilir.
if [ -z "${QUALITYAGENT_SKIP_SETUP:-}" ]; then
  "${CARGO_HOME:-$HOME/.cargo}/bin/qualityagent" setup
fi
echo "Sonraki adım: depo içinde qualityagent doctor"
