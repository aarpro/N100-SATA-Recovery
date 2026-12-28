#!/bin/bash
# Only the allowlisted results go into the existing private Actions artifact.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
out="$PWD/target/review/live"
mkdir -p "$out"
img=N100-SATA-Recovery-0.6.0-beta.5.img
export NSR_FAT_PROBE="$work/fat-probe"
python3 live/tests/chain.py | tee "$work/chain.txt"
curl -fsSL --retry 3 -o "$work/base.iso" https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/alpine-standard-3.22.8-x86_64.iso
bash live/build.sh "$work/base.iso" "$work/$img"
# Copy the untouched image, never the writable VM disk or operator credentials.
cp "$work/$img" "$work/$img.sha256" "$out/"
(cd "$out"; sha256sum -c "$img.sha256")
python3 -m pip install --target "$work/browser" playwright==1.51.0
export PYTHONPATH="$work/browser"
python3 -u live/check-vm.py "$out/$img" | tee "$out/VM.txt"
(cd "$out"; sha256sum -c "$img.sha256")
cp "$work/chain.txt" "$out/chain-synthetic.txt"
