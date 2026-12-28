package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"syscall"
)

const volume = "/backup"

func text(p string) string   { b, _ := os.ReadFile(p); return strings.TrimSpace(string(b)) }
func digest(b []byte) string { return fmt.Sprintf("%x", sha256.Sum256(b)) }
func good(p string) bool {
	i, e := os.Lstat(p)
	return e == nil && i.Mode().IsRegular() && i.Size() < 4096
}

var dev string

const (
	bootStart  = 2048
	bootSize   = 256 * 2048
	storeStart = bootStart + bootSize
	storeSize  = 512 * 2048
)

func layout(hdr []byte, id string) bool {
	if len(hdr) < 4119 || len(id) != 23 || string(hdr[4096:4119]) != id {
		return false
	}
	p := hdr[446:510]
	le := binary.LittleEndian.Uint32
	return hdr[510] == 0x55 && hdr[511] == 0xaa &&
		p[0] == 0x80 && p[4] == 0x0c && le(p[8:]) == bootStart && le(p[12:]) == bootSize &&
		p[16] == 0 && p[20] == 0x0c && le(p[24:]) == storeStart && le(p[28:]) == storeSize &&
		bytes.Equal(p[32:], make([]byte, 32))
}

func partition(path string, start, size int) bool {
	return text(path+"/start") == fmt.Sprint(start) && text(path+"/size") == fmt.Sprint(size)
}

func source() string {
	id := text("/build-id")
	if len(id) != 23 {
		return ""
	}
	var found string
	disks, _ := filepath.Glob("/sys/block/sd*")
	for _, disk := range disks {
		path, _ := filepath.EvalSymlinks(disk)
		if !strings.Contains(path, "/usb") {
			continue
		}
		name := filepath.Base(disk)
		f, e := os.Open("/dev/" + name)
		if e != nil {
			return ""
		}
		var hdr [4608]byte
		_, e = f.ReadAt(hdr[:], 0)
		f.Close()
		if e != nil {
			return ""
		}
		if string(hdr[4096:4119]) != id {
			continue
		}
		part := disk + "/" + name
		if found != "" || !layout(hdr[:], id) ||
			!partition(part+"1", bootStart, bootSize) || !partition(part+"2", storeStart, storeSize) ||
			text(disk+"/queue/logical_block_size") != "512" || text(disk+"/ro") != "0" {
			return ""
		}
		found = "/dev/" + name + "2"
	}
	return found
}

func marker() bool { return good("/backup/build-id") && text("/backup/build-id") == text("/build-id") }
func storeFAT32(b []byte) bool {
	return len(b) == 512 && b[510] == 0x55 && b[511] == 0xaa &&
		binary.LittleEndian.Uint16(b[11:]) == 512 && binary.LittleEndian.Uint16(b[17:]) == 0 &&
		binary.LittleEndian.Uint32(b[28:]) == storeStart && binary.LittleEndian.Uint32(b[32:]) == storeSize &&
		string(b[71:82]) == "NSR-STORE  " && string(b[82:90]) == "FAT32   "
}

func mountStore() string {
	d := source()
	if d == "" {
		return "Не определён единственный USB Live с разделом копий"
	}
	f, err := os.Open(d)
	if err != nil {
		return err.Error()
	}
	var sector [512]byte
	_, err = f.ReadAt(sector[:], 0)
	f.Close()
	if err != nil || !storeFAT32(sector[:]) {
		return "Неверная метка раздела"
	}
	const options = "fmask=0177,dmask=0077,shortname=winnt,check=n,iocharset=iso8859-1,utf8=1,errors=remount-ro"
	flags := uintptr(syscall.MS_NODEV | syscall.MS_NOEXEC | syscall.MS_NOSUID)
	if e := syscall.Mount(d, volume, "vfat", flags|syscall.MS_RDONLY, options); e != nil {
		return e.Error()
	}
	ok := marker() && d == source()
	if syscall.Unmount(volume, 0) != nil || !ok {
		return "Неверная метка раздела"
	}
	if d != source() {
		return "USB заменён"
	}
	if e := syscall.Mount(d, volume, "vfat", flags, options); e != nil {
		return e.Error()
	}
	dev = d
	if !ready() {
		return "Недостаточно места или раздел подменён"
	}
	return "USB Live · FAT32 · раздел копий доступен"
}
func freeBytes() int64 {
	var st syscall.Statfs_t
	if dev == "" || dev != source() || !marker() || !strings.Contains(text("/proc/mounts"), dev+" /backup vfat rw,") || syscall.Statfs(volume, &st) != nil {
		return -1
	}
	return int64(st.Bavail) * st.Bsize
}

func ready() bool {
	return freeBytes() > 40<<20
}
func persist(path string, b []byte) error {
	if !ready() {
		return errors.New("USB unavailable")
	}
	f, e := os.OpenFile(volume+"/"+path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if e != nil {
		return e
	}
	_, e = f.Write(b)
	if e == nil {
		e = f.Sync()
	}
	ce := f.Close()
	if e != nil || ce != nil {
		return errors.New("write/sync")
	}
	dir, e := os.Open(volume)
	if e != nil {
		return e
	}
	defer dir.Close()
	if dir.Sync() != nil || !ready() {
		return errors.New("sync directory")
	}
	got, e := os.ReadFile(volume + "/" + path)
	if e != nil || !bytes.Equal(got, b) || digest(got) != digest(b) {
		return errors.New("verify")
	}
	return nil
}
