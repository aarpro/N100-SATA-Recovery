#!/usr/bin/env bash
# Build the separate GPL helper from pinned upstream sources, never from a NAS.
set -euo pipefail
base="$PWD"
work="$base/target/io-build"
out="$base/target/review/io"
src="$out/source"
mkdir -p "$work" "$src"
work=$(mktemp -d "$work/run.XXXXXX")
export GIT_CEILING_DIRECTORIES="$work"
download(){
  if [[ ! -f "$src/$1" ]]; then
    curl -fsSL --retry 3 "$3" -o "$work/$1"
    echo "$2  $work/$1" | sha256sum -c -
    cp "$work/$1" "$src/$1"
  fi
  echo "$2  $src/$1" | sha256sum -c -
}
download flashrom.tar.gz b77ce458b3b874387270a71805e899ac63f057d7553dc320da7e4c58e750577c https://deb.debian.org/debian/pool/main/f/flashrom/flashrom_1.4.0.orig.tar.gz
download pciutils.tar.gz a03c88a0aab709b1697ca1753766f443e78297f84c7bcd80a82c1422edd7cb42 https://deb.debian.org/debian/pool/main/p/pciutils/pciutils_3.13.0.orig.tar.gz
mkdir "$work"/{fr,pci,headers}
tar -xzf "$src/flashrom.tar.gz" -C "$work/fr" --strip-components=1
tar -xzf "$src/pciutils.tar.gz" -C "$work/pci" --strip-components=1
cp io/{prepare.py,io.c,sfdp.h,mock.c} scripts/{build-io.sh,check-hwseq.py} "$src/"
cp "$work/fr/COPYING" "$src/COPYING-flashrom"
cp "$work/pci/COPYING" "$src/COPYING-pciutils"
cp "${MUSL_COPYRIGHT:-/usr/share/doc/musl/copyright}" "$src/COPYING-musl"
ln -s /usr/include/x86_64-linux-gnu/asm /usr/include/linux /usr/include/asm-generic "$work/headers/"
export CC="${NSR_MUSL_CC:-musl-gcc}" CFLAGS="-idirafter $work/headers" LDFLAGS=-static
export PKG_CONFIG_LIBDIR="$work/lib/lib/pkgconfig"
make -C "$work/pci" -s -j2 CC="$CC" OPT="-O2 -idirafter $work/headers" ZLIB=no DNS=no HWDB=no SHARED=no PREFIX="$work/lib" install-lib
(cd "$work/fr"; python3 "$src/prepare.py")
meson setup "$work/build" "$work/fr" -Dprogrammer=internal,dummy -Ddefault_library=static -Dtests=disabled -Dman-pages=disabled -Dich_descriptors_tool=disabled -Dwerror=false
ninja -C "$work/build" -j4 libflashrom.a
"$CC" -static -O2 -s -I"$work/fr/include" "$src/io.c" "$work/build/libflashrom.a" "$work/lib/lib/libpci.a" -o "$out/nsr-io"
"$out/nsr-io" selftest
sed '/^static volatile uint8_t \*mapbar/,/^}/c\#include "mock.c"' io/io.c >"$work/test.c"
"$CC" -static -O2 -Iio -I"$work/fr/include" "$work/test.c" "$work/build/libflashrom.a" "$work/lib/lib/libpci.a" -Wl,--wrap=mmio_writew,--wrap=mmio_le_writel -o "$work/test"
python3 scripts/check-hwseq.py "$work/test"
(cd "$out"; sha256sum nsr-io source/* >SHA256SUMS; sha256sum -c SHA256SUMS)
