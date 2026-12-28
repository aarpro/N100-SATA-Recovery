package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDrivesByControllerPort(t *testing.T) {
	root := t.TempDir()
	put := func(path, value string) {
		t.Helper()
		if os.MkdirAll(filepath.Dir(root+path), 0755) != nil || os.WriteFile(root+path, []byte(value), 0600) != nil {
			t.Fatal(path)
		}
	}
	link := func(from, to string) {
		t.Helper()
		if os.MkdirAll(filepath.Dir(root+from), 0755) != nil || os.Symlink(root+to, root+from) != nil {
			t.Fatal(from)
		}
	}
	pci := "/devices/pci0000:00/0000:00:17.0"
	put(pci+"/vendor", "0x8086")
	put(pci+"/device", "0x54d3")
	put("/bus/pci/drivers/ahci/test", "")
	link(pci+"/driver", "/bus/pci/drivers/ahci")
	link("/bus/pci/devices/0000:00:17.0", pci)
	for disk, bus := range map[string]string{"sda": pci+"/ata9", "sdb": "/usb", "sdc": pci+"/ata5", "sdd": "/other/ata3"} {
		path := bus + "/host/block/" + disk
		put(path+"/size", "19531250000\n")
		put(path+"/device/type", "0\n")
		put(path+"/device/model", disk+" model\n")
		link("/block/"+disk, path)
	}
	put("/class/ata_port/ata9/port_no", "2")
	put("/class/ata_port/ata5/port_no", "1")
	put("/class/ata_device/dev9.0/id", strings.Repeat("3030 ", 27)+"4142 4344 "+strings.Repeat("2020 ", 227))
	got := sataDrives(root)
	if len(got) != 2 || got[0].Port != 0 || got[0].Model != "sdc model" ||
		got[1].Port != 1 || got[1].Model != "ABCD" || got[1].Bytes != 10000000000000 {
		t.Fatalf("drive mapping: %+v", got)
	}
	put("/class/ata_port/ata9/port_no", "unknown")
	if sataDrives(root) != nil {
		t.Fatal("guessed a port number")
	}
}
