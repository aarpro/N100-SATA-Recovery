package main

import (
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
)

type sataDisk struct {
	Port  int
	Model string
	Bytes uint64
}

var ataBus = regexp.MustCompile("^ata([0-9]+)$")

// Only ATA IDENTIFY words 27..46 contain the model. Never return the raw ID.
func ataModel(path, fallback string) string {
	id := strings.Fields(text(path))
	if len(id) == 256 {
		var m strings.Builder
		for _, word := range id[27:47] {
			v, err := strconv.ParseUint(word, 16, 16)
			if err != nil || len(word) != 4 || v>>8 < 32 || v>>8 > 126 || v&255 < 32 || v&255 > 126 {
				return fallback
			}
			m.WriteByte(byte(v >> 8))
			m.WriteByte(byte(v))
		}
		if model := strings.TrimSpace(m.String()); model != "" {
			return model
		}
	}
	return fallback
}

// Linux ataN is a global bus number. port_no is local to the controller,
// numbered from one, while AHCI PI uses bit zero for its first port.
func sataDrives(root string) []sataDisk {
	var controller string
	devices, _ := filepath.Glob(root + "/bus/pci/devices/*")
	for _, d := range devices {
		if text(d+"/vendor") != "0x8086" || text(d+"/device") != "0x54d3" {
			continue
		}
		driver, err := filepath.EvalSymlinks(d + "/driver")
		if controller != "" || err != nil || driver != root+"/bus/pci/drivers/ahci" {
			return nil
		}
		controller, _ = filepath.EvalSymlinks(d)
	}
	if controller == "" {
		return nil
	}
	out := []sataDisk{}
	blocks, err := filepath.Glob(root + "/block/sd*")
	if err != nil {
		return nil
	}
	for _, disk := range blocks {
		p, err := filepath.EvalSymlinks(disk)
		if err != nil || !strings.HasPrefix(p, controller+"/") || text(disk+"/device/type") != "0" {
			continue
		}
		bus, _, _ := strings.Cut(strings.TrimPrefix(p, controller+"/"), "/")
		n := ataBus.FindStringSubmatch(bus)
		if n == nil {
			continue
		}
		port, err := strconv.Atoi(text(root + "/class/ata_port/" + bus + "/port_no"))
		if err != nil || port < 1 || port > 32 {
			return nil
		}
		sectors, _ := strconv.ParseUint(text(disk+"/size"), 10, 55)
		model := ataModel(root+"/class/ata_device/dev"+n[1]+".0/id", text(disk+"/device/model"))
		out = append(out, sataDisk{port - 1, model, sectors * 512})
	}
	sort.SliceStable(out, func(i, j int) bool { return out[i].Port < out[j].Port })
	return out
}
