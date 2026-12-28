#!/bin/bash
# Debian 13, Alpine Standard 3.22.8 x86_64, готовый target/review/io.
set -euo pipefail
base=$(pwd)
test "$#" = 2
iso=$(realpath "$1")
echo "1b42dcd5607b28e48577b31856d831929172d286c53d61893e3b4b7f1b17e7a3  $iso" | sha256sum -c -
out=$(realpath -m "$2")
test ! -e "$out"
d=$(mktemp -d)
trap 'rm -rf -- "$d"' EXIT
r=$d/root
mkdir -p "$r"
(cd target/review/io && sha256sum -c SHA256SUMS >/dev/null)
export NSR_IO_HASH=$(sha256sum target/review/io/nsr-io|cut -d' ' -f1)
CARGO_TARGET_DIR=target/live cargo build --release --locked --example n100-live --target x86_64-unknown-linux-musl
CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o "$d/live" live/main.go live/net.go live/storage.go live/screen.go live/english.go live/overview.go live/firmware.go
cd "$d"
bsdtar xf "$iso" boot
chmod -R u+rwX boot
gzip -dc boot/initramfs-lts | (cd root; cpio -idm --quiet --no-absolute-filenames)
unsquashfs -processors 2 -no-progress -d extras boot/modloop-lts 'modules/*/kernel/drivers/net/ethernet/intel/igc/*' 'modules/*/kernel/drivers/net/ethernet/intel/igb/*' 'modules/*/kernel/drivers/net/ethernet/intel/e1000e/*' 'modules/*/kernel/drivers/ptp/*' 'modules/*/kernel/drivers/pps/*' 'modules/*/kernel/drivers/i2c/algos/*' 'modules/*/kernel/drivers/hwmon/*' 'modules/*/kernel/drivers/dca/*' 'modules/*/kernel/net/packet/*' 'modules/*/kernel/fs/efivarfs/*'
chmod -R u+rwX extras root
# Omit the distribution's unrelated device firmware from the initramfs.
if test -d root/lib/firmware; then mv root/lib/firmware excluded-firmware; fi
cp -r extras/modules root/lib/
depmod -b "$r" 6.12.115-0-lts
mkdir -p root/{lib64,glibc,root/.ssh,backup,tmp,licenses}
cp "$base"/target/live/x86_64-unknown-linux-musl/release/examples/n100-live "$base"/target/review/io/nsr-io live root/bin/
cp "$base"/live/{init,dhcp} root/
gzip -dc "${FONTS:-/usr/share/consolefonts}/CyrSlav-Fixed16.psf.gz" >root/font.psf
chmod 755 root/{init,dhcp}
cp "$(command -v dropbear)" "$(command -v dropbearkey)" root/bin/
for lib in $(ldd root/bin/dropbear | awk '/=> \// {print $3}'); do cp -L "$lib" root/glibc/; done
cp -L /lib64/ld-linux-x86-64.so.2 root/lib64/
# Dropbear из Debian/Ubuntu сверяет пароль через crypt и локальную shadow.
# Учётные данные одноразовой системы не связаны с установленной ОС.
test -f root/glibc/libcrypt.so.1
rm -f root/etc/shadow
printf 'root:%s:19000:0:99999:7:::\n' "$(printf '%s\n' recovery | openssl passwd -6 -stdin)" >root/etc/shadow
grep -q '^root:[$]6[$]' root/etc/shadow
chmod 600 root/etc/shadow
for name in console-setup-linux dropbear-bin libtomcrypt1 libtommath1 libc6 libgmp10 zlib1g libcrypt1; do
 for doc in /usr/share/doc "${DOCROOT:-/usr/share/doc}"; do
 if test -f "$doc/$name/copyright"; then cp -L "$doc/$name/copyright" "root/licenses/$name"; break; fi
 done
done
cp "$base"/target/review/io/source/COPYING* root/licenses/
id=NSR$(od -An -N10 -tx1 /dev/urandom|tr -d ' ' | tr a-f A-F)
echo "$id" >root/build-id
umask 077
truncate -s 512M data.fat
mkfs.fat -F 32 -h 526336 -g 255/32 -n NSR-STORE data.fat
mcopy -i data.fat root/build-id ::/build-id
mtype -i data.fat ::/build-id | cmp - root/build-id

(cd root; find . -print0 | cpio --null --quiet -o -H newc --owner=0:0 | gzip -1) >boot/initramfs-lts
args='quiet fbcon=nodefer console=tty0 console=ttyS0,115200 panic=0'
# Один активный FAT32 для BIOS и UEFI. Раздел копий создаётся отдельно.
trap 'echo "Ошибка подготовки IMG, строка $LINENO" >&2' ERR
truncate -s 256M system.fat
mkfs.fat -F 32 -h 2048 -g 255/63 -n N100-SATA system.fat
syslinux --install system.fat
# Синхронизировать резервный загрузочный сектор FAT32 после установки SYSLINUX.
dd if=system.fat of=system.fat bs=512 count=1 seek=6 conv=notrunc status=none
mbr=/usr/lib/syslinux/mbr/mbr.bin
module=/usr/lib/syslinux/modules/bios/ldlinux.c32
test -s "$mbr" && test -s "$module"
printf 'DEFAULT live\nPROMPT 0\nTIMEOUT 10\nLABEL live\nKERNEL /vmlinuz\nINITRD /initrd\nAPPEND %s\n' "$args" >syslinux.cfg
cat >grub.cfg <<EOF
search --no-floppy --file --set=root /$id
linux /vmlinuz $args
initrd /initrd
boot
EOF
grub-mkstandalone -O x86_64-efi --locales="" --fonts="" --themes="" \
  --modules="part_msdos fat search search_fs_file linux" \
  -o BOOTX64.EFI "boot/grub/grub.cfg=grub.cfg"
mmd -i system.fat ::/EFI
mmd -i system.fat ::/EFI/BOOT
mcopy -o -i system.fat BOOTX64.EFI ::/EFI/BOOT/
mcopy -o -i system.fat boot/vmlinuz-lts ::/vmlinuz
mcopy -o -i system.fat boot/initramfs-lts ::/initrd
mcopy -o -i system.fat syslinux.cfg ::/
if ! mdir -a -i system.fat ::/ldlinux.c32 >/dev/null 2>&1; then
  mcopy -o -i system.fat "$module" ::/ldlinux.c32
fi
mcopy -o -i system.fat root/build-id "::/$id"
mdir -a -i system.fat ::/EFI/BOOT
fsck.fat -n system.fat
fsck.fat -n data.fat

# Работать только с обычными файлами. Разделы выровнены по 1 МиБ.
python3 - "$mbr" "$id" "$out" <<'PY'
import os
from pathlib import Path
import shutil
import struct
import sys

def chs(lba):
    cyl, rem = divmod(lba, 255 * 63)
    head, sector = divmod(rem, 63)
    return bytes((head, sector + 1 | (cyl >> 2 & 0xc0), cyl & 255))

code = Path(sys.argv[1]).read_bytes()
assert 0 < len(code) <= 440
hdr = bytearray(1 << 20)
hdr[:len(code)] = code
hdr[440:444] = os.urandom(4)
hdr[510:512] = b'\x55\xaa'
marker = sys.argv[2].encode("ascii")
assert len(marker) == 23
hdr[4096:4119] = marker
parts = (("system.fat", 0x80, 0x0c, 256), ("data.fat", 0, 0x0c, 512))
start = 2048
for i, (name, active, kind, mib) in enumerate(parts):
    assert Path(name).stat().st_size == mib << 20
    count = mib * 2048
    struct.pack_into("<B3sB3sII", hdr, 446 + 16*i, active, chs(start),
                     kind, chs(start + count - 1), start, count)
    start += count
with open(sys.argv[3], "xb") as out:
    out.write(hdr)
    for name, *_ in parts:
        with open(name, "rb") as src:
            shutil.copyfileobj(src, out, 1 << 20)
    assert out.tell() == 769 << 20
PY
(cd "$(dirname "$out")"; sha256sum "$(basename "$out")" >"$(basename "$out").sha256")
