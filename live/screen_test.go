package main

import (
	"bufio"
	"io"
	"net"
	"strings"
	"testing"
	"time"
	"unicode/utf8"
)

func TestHomeWhileBusy(t *testing.T) {
	gate.Lock()
	defer gate.Unlock()
	a, b := net.Pipe()
	defer a.Close()
	go terminal(b)
	a.SetDeadline(time.Now().Add(2 * time.Second))
	view, err := readHome(a, bufio.NewReader(a))
	if err != nil || !strings.Contains(view, title) || strings.Contains(view, "Busy") || strings.Contains(view, "status •") {
		t.Fatal(view, err)
	}
	for _, part := range []string{"Local menu", "Choice", "Enter a number", "Technical diagnostics", "Repair SATA", "Shut down"} {
		if strings.Contains(view, part) {
			t.Fatal("Обнаружен пункт локального меню", part)
		}
	}
	for _, line := range strings.Split(view, "\n") {
		if utf8.RuneCountInString(line) > 80 {
			t.Fatal("Длинная строка", line)
		}
	}
}

func TestScreenRejectsCommands(t *testing.T) {
	gate.Lock()
	defer gate.Unlock()
	for _, key := range []string{"1", "2", "3", "4", "5", "6", "7", "0", "status"} {
		a, b := net.Pipe()
		go terminal(b)
		a.SetDeadline(time.Now().Add(2 * time.Second))
		if _, err := io.WriteString(a, key+"\n"); err != nil {
			a.Close()
			t.Fatal(err)
		}
		_, err := bufio.NewReader(a).ReadByte()
		a.Close()
		if err != io.EOF {
			t.Fatalf("Экран принял команду %q: %v", key, err)
		}
	}
}

func TestEnglishReplies(t *testing.T) {
	nonce := "CONFIRM-" + token()
	checksum := strings.Repeat("c0", 32)
	for _, tc := range []struct{ in, want string }{
		{"USB Live · FAT32 · раздел копий доступен", "USB Live | FAT32 | backup partition available"},
		{"AHCI PI недоступна: чтение AHCI BAR5 через nsr-io: exit status: 11", "AHCI PI unavailable: reading AHCI BAR5 via nsr-io: exit status: 11"},
		{"СТОП / STOP: Требуется Intel N100. Автоматического повтора и перезагрузки нет.", "STOP: Intel N100 required. No automatic retry or restart."},
		{"Копия проверена / verified SHA256=" + checksum + "\n" + nonce, "Backup verified SHA256=" + checksum + "\n" + nonce},
		{"Время истекло. Отменено до записи. Копия сохранена.", "Timed out. Cancelled before writing. Backup saved."},
		{"0x03 · доступны порты 0 и 1", "0x03 | ports 0 and 1 available"},
	} {
		if got := english(tc.in); got != tc.want {
			t.Errorf("%q => %q, want %q", tc.in, got, tc.want)
		}
	}
	for _, s := range []string{home(), english(uncertain), english("Пример 0x54a4")} {
		if len(s) != utf8.RuneCountInString(s) {
			t.Fatalf("Non-ASCII console output: %q", s)
		}
	}
}

func TestWebActions(t *testing.T) {
	for _, item := range []struct{ label, element string }{
		{"Technical diagnostics", `fetch('/status'`},
		{"Save current BIOS", `data-op="backup"`},
		{"Repair SATA", `data-op="fix"`},
		{"Roll back SATA", `data-op="restore"`},
		{"Restart device", `send('reboot')`},
		{"Copy report", `id="report"`},
		{"Test saving to USB", `data-op="test"`},
		{"Simulate CMOS", `data-op="model"`},
		{"Shut down device", `send('poweroff')`},
	} {
		if !strings.Contains(page, item.element) || !strings.Contains(page, `data-en="`+item.label+`"`) {
			t.Fatalf("Нет действия в веб-панели: %+v", item)
		}
	}
}
