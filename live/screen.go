package main

import (
	"bufio"
	"fmt"
	"net"
	"path/filepath"
	"strings"
	"sync/atomic"
	"time"
)

const title = "N100 SATA Recovery 0.6.0-beta.4"
const clearScreen = "\033[0m\033[2J\033[H"

// Данные о сети публикуются после открытия порта панели.
// Отрисовка не захватывает блокировку аппаратных операций.
var panelAddress atomic.Value

func networkLine() string {
	if s, ok := panelAddress.Load().(string); ok {
		return english(s)
	}
	ports, _ := filepath.Glob("/sys/class/net/eth*")
	if len(ports) == 0 {
		return "No network adapter found. Check the network connection."
	}
	for _, port := range ports {
		if text(port+"/carrier") == "1" {
			return "Waiting for an IP address (DHCP)..."
		}
	}
	return "No link. Check the network cable and router port."
}

func home() string {
	return fmt.Sprintf("%s\033[?25l\033[1;36m  %s\033[0m\n\n  %s\n\n  USB drive at startup\n  %s\n",
		clearScreen, title, networkLine(), english(storage))
}

// Экран только выводит сведения. Запрос не зависит от ввода с клавиатуры.
func readHome(c net.Conn, reader *bufio.Reader) (string, error) {
	if _, err := fmt.Fprintln(c, "home"); err != nil {
		return "", err
	}
	var result strings.Builder
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			return "", err
		}
		if line == ".\n" {
			return strings.TrimSuffix(result.String(), "\n"), nil
		}
		result.WriteString(line)
	}
}

func screen() {
	c, err := net.Dial("unix", "/run/live.sock")
	if err != nil {
		fmt.Print(clearScreen, "  ", title, "\n\n  Waiting for the control service...\n")
		return
	}
	defer c.Close()
	reader := bufio.NewReader(c)
	last := ""
	for {
		view, err := readHome(c, reader)
		if err != nil {
			fmt.Println("\nConnection lost. Keep the device powered on during a write.")
			return
		}
		if view != last {
			fmt.Print(view)
			last = view
		}
		time.Sleep(2 * time.Second)
	}
}
