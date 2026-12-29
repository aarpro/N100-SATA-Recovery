package main

import (
	"path/filepath"
	"os/exec"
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
func sataController(root string) string {
	var controller string
	devices, _ := filepath.Glob(root + "/bus/pci/devices/*")
	for _, d := range devices {
		if text(d+"/vendor") != "0x8086" || text(d+"/device") != "0x54d3" {
			continue
		}
		driver, err := filepath.EvalSymlinks(d + "/driver")
		if controller != "" || err != nil || driver != root+"/bus/pci/drivers/ahci" {
			return ""
		}
		controller, _ = filepath.EvalSymlinks(d)
	}
	return controller
}

func sataDrives(root string) []sataDisk {
	controller := sataController(root)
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

type linkInfo struct {
	Port int
	Speed string
	Errors, Reconnects int
	Observed bool
}

var speedPattern = regexp.MustCompile("^([136])\\.(0|5) Gbps$")
var ataEvent = regexp.MustCompile("^(?:<\\d+>)?(?:\\[\\s*[0-9.]+\\]\\s*)?ata([0-9]+)(?:\\.[0-9]+)?: (.*)$")

// The ring buffer may wrap. Never infer stability from a missing boot record.
// Count a reconnect only after an earlier link-up for the same ATA bus.
func linkEvents(bus, speed, log string, port int) linkInfo {
	status := linkInfo{Port: port}
	if speedPattern.MatchString(speed) {
		status.Speed = strings.TrimSuffix(speed, " Gbps")
	}
	up := false
	for _, line := range strings.Split(log, "\n") {
		m := ataEvent.FindStringSubmatch(strings.TrimSpace(line))
		if m == nil || "ata"+m[1] != bus {
			continue
		}
		msg := m[2]
		switch {
		case strings.HasPrefix(msg,"SATA link up "):
			if up { status.Reconnects++ }
			up = true
			status.Observed = true
		case strings.HasPrefix(msg,"SATA link down"):
			if up { status.Errors++ }
			status.Observed = true
		case strings.Contains(msg, "SError: {"), strings.Contains(msg, "Emask 0x10"),
			strings.Contains(msg, "ATA bus error"), strings.Contains(msg, "ICRC"),
			strings.Contains(msg, "COMRESET failed"), strings.Contains(msg, "SATA link slow to respond"),
			strings.Contains(msg, "hard resetting link") && up:
			status.Errors++
		}
	}
	return status
}

func sataLinks(root, log string) []linkInfo {
	c := sataController(root)
	if c == "" { return nil }
	buses, _ := filepath.Glob(c+"/ata*")
	var out []linkInfo
	for _, path := range buses {
		bus := filepath.Base(path)
		match := ataBus.FindStringSubmatch(bus)
		if match == nil { continue }
		port, err := strconv.Atoi(text(root+"/class/ata_port/"+bus+"/port_no"))
		if err != nil || port < 1 || port > 2 { continue }
		speed := text(root+"/class/ata_link/link"+match[1]+"/sata_spd")
		out = append(out,linkEvents(bus,speed,log,port-1))
	}
	return out
}

func overviewData() map[string]any {
	log, err := exec.Command("/bin/busybox", "dmesg").Output()
	if err != nil { log = nil }
	return map[string]any{
		"drives": sataDrives("/sys"), "links": sataLinks("/sys",string(log)),
		"free": freeBytes(), "check": bootResult, "setup": setupAvailable(),
		"menu": menuOverview(),
	}
}
