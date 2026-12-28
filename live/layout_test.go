package main

import (
	"encoding/binary"
	"testing"
)

func TestUSBLayout(t *testing.T) {
	id := "NSR0123456789ABCDEF0123"
	h := make([]byte, 4608)
	copy(h[4096:], id)
	h[510], h[511] = 0x55, 0xaa
	p := h[446:510]
	p[0], p[4], p[20] = 0x80, 0x0c, 0x0c
	for offset, value := range map[int]uint32{8: 2048, 12: 524288, 24: 526336, 28: 1048576} {
		binary.LittleEndian.PutUint32(p[offset:], value)
	}
	if !layout(h, id) || layout(h[:512], id) {
		t.Fatal("IMG")
	}
	p[20] = 0x83
	if layout(h, id) {
		t.Fatal("Принята старая разметка ext4")
	}
	p[20] = 0x0c
	for _, i := range []int{446, 450, 454, 458, 462, 466, 470, 474, 482, 498, 510, 511, 4096} {
		h[i] ^= 1
		if layout(h, id) {
			t.Fatal("Принята изменённая разметка", i)
		}
		h[i] ^= 1
	}
}

func TestStoreFAT32(t *testing.T) {
	b := make([]byte, 512)
	b[510], b[511] = 0x55, 0xaa
	binary.LittleEndian.PutUint16(b[11:], 512)
	binary.LittleEndian.PutUint32(b[28:], storeStart)
	binary.LittleEndian.PutUint32(b[32:], storeSize)
	copy(b[71:], "NSR-STORE  FAT32   ")
	if !storeFAT32(b) || storeFAT32(b[:511]) {
		t.Fatal("FAT32")
	}
	for _, i := range []int{11, 17, 28, 32, 71, 82, 510} {
		b[i] ^= 1
		if storeFAT32(b) {
			t.Fatal("Принят изменённый раздел", i)
		}
		b[i] ^= 1
	}
}
