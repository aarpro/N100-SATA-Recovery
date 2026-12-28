#!/usr/bin/env bash
set -euo pipefail
version=$(python3 scripts/version.py)
cargo test --locked
cargo test --locked --example n100-live
CGO_ENABLED=0 go test live/*.go
bash scripts/build-io.sh
bash live/ci.sh
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
target/live/x86_64-unknown-linux-musl/release/examples/n100-live bios-model "$tmp/live.cmtest"
cd target/review/live
img="N100-SATA-Recovery-$version.img"
sha256sum -c "$img.sha256"
