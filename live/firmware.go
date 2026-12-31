package main

import (
	"bytes"
	"encoding/binary"
	"os"
	"os/exec"
	"strings"
	"syscall"
)

const efiGlobal = "-8be4df61-93ca-11d2-aa0d-00e098032b8c"

// Preserve unrelated indications and set only EFI_OS_INDICATIONS_BOOT_TO_FW_UI.
func setupValue(supported, current []byte) []byte {
	if len(supported) != 12 || supported[4]&1 == 0 {
		return nil
	}
	if current == nil {
		current = []byte{7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0}
	}
	if len(current) != 12 || binary.LittleEndian.Uint32(current) != 7 {
		return nil
	}
	next := bytes.Clone(current)
	next[4] |= 1
	return next
}

func firmwareSetup(write bool) bool {
	if _, err := os.Stat("/sys/firmware/efi"); err != nil {
		return false
	}
	dir, err := os.MkdirTemp("/run", "setup-")
	if err != nil {
		return false
	}
	defer os.Remove(dir)
	flags := uintptr(syscall.MS_NOSUID | syscall.MS_NODEV | syscall.MS_NOEXEC)
	if !write {
		flags |= syscall.MS_RDONLY
	}
	if syscall.Mount("efivarfs", dir, "efivarfs", flags, "") != nil {
		return false
	}
	defer syscall.Unmount(dir, 0)
	s, err := os.ReadFile(dir + "/OsIndicationsSupported" + efiGlobal)
	if err != nil {
		return false
	}
	path := dir + "/OsIndications" + efiGlobal
	old, err := os.ReadFile(path)
	if err != nil && !os.IsNotExist(err) {
		return false
	}
	next := setupValue(s, old)
	if next == nil {
		return false
	}
	if !write || bytes.Equal(old, next) {
		return true
	}
	mode := os.O_WRONLY | syscall.O_NOFOLLOW
	if old == nil {
		mode |= os.O_CREATE | os.O_EXCL
	}
	f, err := os.OpenFile(path, mode, 0600)
	if err != nil {
		return false
	}
	n, err := f.Write(next)
	closed := f.Close()
	if err != nil || n != len(next) || closed != nil {
		return false
	}
	got, err := os.ReadFile(path)
	return err == nil && bytes.Equal(got, next)
}

func setupAvailable() bool { return !stop && !failed && firmwareSetup(false) }

// Under gate. The overview never triggers a full SPI read. The helper
// recomputes the proof from fresh firmware, storage and CMOS at commit.
var lastMenu string

func menuOverview() string {
	if stop || failed || bootResult == "pending" || !ready() {
		return "blocked"
	}
	if lastMenu == "" {
		return "idle"
	}
	return lastMenu
}

func menuStatus() string {
	lastMenu = ""
	if menuOverview() == "blocked" {
		return "blocked"
	}
	out, err := exec.Command("/bin/n100-live", "menu-status").Output()
	if err != nil {
		lastMenu = "unavailable"
	} else {
		lastMenu = strings.TrimSpace(string(out))
	}
	return lastMenu
}

func menuCommand(op string, data []byte) string {
	want := map[string]string{"menu-enable": "enable", "menu-restore": "restore", "menu-disable": "manual"}[op]
	status := menuOverview()
	if want == "" || !strings.HasPrefix(status, want+" ") || string(data) != "CMOS "+status {
		return "Настройки не изменены. Обновите страницу и проверьте совместимость."
	}
	lastMenu = ""
	cmd := exec.Command("/bin/n100-live", op)
	cmd.Stdin = bytes.NewReader(data)
	out, err := cmd.Output()
	if err != nil || string(out) != "verified\n" {
		return "Не удалось подтвердить изменение CMOS. Проверьте состояние меню, не повторяйте запись."
	}
	menuStatus()
	return "Значение CMOS проверено. Перезагрузите устройство и проверьте меню BIOS."
}
