package main

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

func token() string {
	b := make([]byte, 24)
	if _, e := rand.Read(b); e != nil {
		panic(e)
	}
	return hex.EncodeToString(b)
}

var addr, storage string
var gate sync.Mutex

// Only this boot's verified SPI observations. Never infer A/B from PI or old files.
var verifiedBIOS atomic.Value
var bootResult string // read or changed under gate once the server starts

func checkBoot() {
	verifiedBIOS.Store("")
	bootResult = "unverified"
	out, err := exec.Command("/bin/n100-live", "boot-state").Output()
	f := strings.Fields(string(out))
	if err != nil || len(f) != 2 || (f[0] != "A" && f[0] != "B") {
		return
	}
	verifiedBIOS.Store(f[0])
	switch f[1] {
	case "restored", "missing", "rolled-back", "pending", "none", "mismatch":
		bootResult = f[1]
	}
}

func biosState() string {
	state, _ := verifiedBIOS.Load().(string)
	return state
}

func observeBIOS(line string) {
	const prefix = "Копия проверена / verified "
	if !strings.HasPrefix(line, prefix) {
		return
	}
	switch {
	case strings.HasPrefix(line, prefix+"Original PI="):
		verifiedBIOS.Store("A")
	case strings.HasPrefix(line, prefix+"Corrected PI="):
		verifiedBIOS.Store("B")
	default:
		verifiedBIOS.Store("")
	}
}

type pending struct {
	owner, word, nonce string
	pipe               io.WriteCloser
	cmd                *exec.Cmd
	out                *bufio.Reader
	deadline           time.Time
}

var task *pending
var expiredOwner string
var stop, failed bool

const uncertain = "СТОП. Результат не подтверждён. Не выключайте и не повторяйте операцию."

func abort() string {
	task.pipe.Close()
	data, e := io.ReadAll(task.out)
	err := task.cmd.Wait()
	task = nil
	if e != nil || err != nil || string(data) != "LIVE-CANCELLED\n" {
		failed = true
		return uncertain
	}
	return "Отменено до записи. Копия сохранена. Для новой попытки выберите действие заново."
}

// Fixed role from the panel. Never interpret a client path. Return the latest
// numbered attempt, including a verified copy retained after cancellation.
func latest(name string) string {
	if name != "original" && name != "again" && name != "restore" {
		return name
	}
	matches, _ := filepath.Glob(volume + "/" + name + "-[0-9][0-9][0-9][0-9][0-9][0-9].nsr")
	if len(matches) == 0 {
		return name
	}
	return strings.TrimSuffix(filepath.Base(matches[len(matches)-1]), ".nsr")
}
func validBackup(name string) []byte {
	return exactBackup(latest(name))
}

func exactBackup(name string) []byte {
	if !ready() {
		return nil
	}
	p := volume + "/" + name + ".nsr"
	st, e := os.Lstat(p)
	if e != nil || !st.Mode().IsRegular() || st.Size() != 16777321 {
		return nil
	}
	b, e := os.ReadFile(p)
	if e != nil || len(b) != 16777321 || string(b[:8]) != "NSR10001" || digest(b[:len(b)-64]) != string(b[len(b)-64:]) {
		return nil
	}
	return b
}
// Маска драйвера относится к моменту загрузки. Использовать только для вывода.
// Ни журнал целиком, ни строки с данными дисков в панель не передаются.
func bootPortMask(log, bdf string) string {
	tag := "ahci " + bdf + ": "
	found := ""
	for _, line := range strings.Split(log, "\n") {
		_, msg, ok := strings.Cut(line, tag)
		if !ok {
			continue
		}
		left, right, ok := strings.Cut(msg, " ports implemented (port mask 0x")
		if !ok {
			continue
		}
		var mask string
		switch {
		case (left == "1/1" || left == "1/2") && (right == "1)" || right == "01)"):
			mask = "0x01 · доступен только порт 0"
		case left == "2/2" && (right == "3)" || right == "03)"):
			mask = "0x03 · доступны порты 0 и 1"
		default:
			return ""
		}
		if found != "" && found != mask {
			return ""
		}
		found = mask
	}
	return found
}

func bootPorts() string {
	devices, _ := filepath.Glob("/sys/bus/pci/devices/*")
	bdf := ""
	for _, path := range devices {
		if text(path+"/vendor") != "0x8086" || text(path+"/device") != "0x54d3" {
			continue
		}
		if bdf != "" {
			return ""
		}
		driver, err := os.Readlink(path + "/driver")
		if err != nil || filepath.Base(driver) != "ahci" {
			return ""
		}
		bdf = filepath.Base(path)
	}
	if bdf == "" {
		return ""
	}
	log, err := exec.Command("/bin/busybox", "dmesg").Output()
	if err != nil {
		return ""
	}
	return bootPortMask(string(log), bdf)
}

func status() string {
	profile, _ := exec.Command("/bin/n100-live", "diagnose").CombinedOutput()
	ports := ""
	if bytes.Contains(profile, []byte("AHCI PI недоступна")) {
		if mask := bootPorts(); mask != "" {
			ports = "SATA при загрузке (журнал драйвера AHCI) · маска " + mask + "\n"
		} else {
			ports = "Маска SATA в журнале загрузки не подтверждена.\n"
		}
	}
	store := storage
	if !ready() {
		store = "USB недоступен или менее 40 МиБ свободно"
	}
	if ready() && good("/backup/test") && text("/backup/test") == digest([]byte(text("/build-id"))) {
		store += " · контрольный файл проверен"
	}
	for _, n := range []string{"original", "backup", "restore", "again", "simulation"} {
		n = latest(n)
		if st, e := os.Lstat(volume + "/" + n + ".nsr"); e == nil && st.Mode().IsRegular() {
			store += " · " + n + ".nsr (проверка при выгрузке)"
		}
	}
	return title + " • " + addr + "\n" + sshStatus + "\n" + store + "\n" + ports + string(profile)
}
// Один временный ключ сервера на весь запуск. Проверку пароля
// выполняет Dropbear. Закрытый ключ не покидает оперативную память.
var sshStatus = "SSH offline"

func ed25519(line string) (string, string) {
	f := strings.Fields(line)
	if len(f) < 2 || f[0] != "ssh-ed25519" {
		return "", ""
	}
	b, err := base64.StdEncoding.DecodeString(f[1])
	if err != nil || len(b) != 51 || string(b[:19]) != "\x00\x00\x00\x0bssh-ed25519\x00\x00\x00\x20" {
		return "", ""
	}
	h := sha256.Sum256(b)
	return "ssh-ed25519 " + f[1], "SHA256:" + base64.RawStdEncoding.EncodeToString(h[:])
}

func startSSH(ip net.IP, subnet *net.IPNet) {
	c := exec.Command("/bin/dropbearkey", "-t", "ed25519", "-f", "/run/host")
	c.Env = []string{"LD_LIBRARY_PATH=/glibc"}
	out, err := c.CombinedOutput()
	if err != nil {
		return
	}
	var pub, fingerprint string
	for _, line := range strings.Split(string(out), "\n") {
		if pub, fingerprint = ed25519(line); pub != "" {
			break
		}
	}
	if pub == "" {
		return
	}
	l, err := net.ListenTCP("tcp4", &net.TCPAddr{IP: ip, Port: 22})
	if err != nil {
		return
	}
	sshStatus = "SSH root@" + ip.String() + ":22 " + fingerprint
	go serveSSH(l, subnet)
}

func sshPeer(ip net.IP, subnet *net.IPNet) bool {
	return ip.To4() != nil && ip.IsPrivate() && subnet != nil && subnet.Contains(ip)
}

func serveSSH(l *net.TCPListener, subnet *net.IPNet) {
	defer l.Close()
	slots := make(chan struct{}, 8)
	for {
		c, err := l.AcceptTCP()
		if err != nil {
			return
		}
		if !sshPeer(c.RemoteAddr().(*net.TCPAddr).IP, subnet) {
			c.Close()
			continue
		}
		select {
		case slots <- struct{}{}:
		default:
			c.Close()
			continue
		}
		fd, err := c.File()
		c.Close()
		if err != nil {
			<-slots
			continue
		}
		go func(socket *os.File) {
			defer func() { <-slots }()
			defer socket.Close()
			// В режиме inetd передаём уже проверенное соединение.
			cmd := exec.Command("/bin/dropbear", "-i", "-E", "-j", "-k", "-r", "/run/host")
			cmd.Env = []string{"LD_LIBRARY_PATH=/glibc", "PATH=/bin:/sbin"}
			cmd.Stdin, cmd.Stdout = socket, socket
			var log bytes.Buffer
			cmd.Stderr = &log
			if err := cmd.Run(); err != nil {
				os.WriteFile("/run/ssh-last.log", log.Bytes(), 0600)
			}
		}(fd)
	}
}

// Independent of gate and auth, both held for the duration of a POST.
// A poll can only observe the current request of its own session.
var progress struct {
	sync.Mutex
	owner, stage string
}

func setProgress(owner, stage string) {
	progress.Lock()
	progress.owner, progress.stage = owner, stage
	progress.Unlock()
}

func currentStage(owner string) string {
	progress.Lock()
	defer progress.Unlock()
	if owner != "" && owner == progress.owner {
		return progress.stage
	}
	return ""
}

func collectLine(owner, line string, msg *bytes.Buffer) {
	if strings.HasPrefix(line, "@NSR:") && strings.HasSuffix(line, "\n") {
		stage := line[5 : len(line)-1]
		switch stage {
		case "read1", "read2", "save", "check", "recheck", "write", "verify", "journal":
			setProgress(owner, stage)
			return
		}
	}
	msg.WriteString(line)
}

func finalOutput(owner string, r *bufio.Reader) ([]byte, error) {
	var msg bytes.Buffer
	for {
		line, err := r.ReadString('\n')
		collectLine(owner, line, &msg)
		if err == io.EOF {
			return msg.Bytes(), nil
		}
		if err != nil {
			return msg.Bytes(), err
		}
	}
}

func operation(owner, op string, data []byte) string {
	if !gate.TryLock() {
		return "Занято"
	}
	defer gate.Unlock()
	if stop {
		return "Выключение"
	}
	if failed {
		return "СТОП. Результат неизвестен, оставьте питание включённым"
	}
	if task == nil && expiredOwner != "" && expiredOwner == owner && (op == "cancel" || strings.HasPrefix(op, "CONFIRM-")) {
		return "Время истекло. Отменено до записи. Для новой попытки выберите действие заново."
	}
	if task != nil {
		if time.Now().After(task.deadline) {
			return "Время истекло. " + abort()
		}
		if task.owner != owner {
			return "Занято"
		}
		if op == "cancel" {
			return abort()
		}
		if op != "CONFIRM-"+task.nonce {
			return "Ожидается отдельное подтверждение"
		}
		setProgress(owner, "recheck")
		defer setProgress("", "")
		word := task.word
		bootResult = "unverified"
		verifiedBIOS.Store("")
		fmt.Fprintln(task.pipe, word)
		task.pipe.Close()
		out, e := finalOutput(owner, task.out)
		err := task.cmd.Wait()
		task = nil
		if e != nil || err != nil || !bytes.Contains(out, []byte("OK SHA256=")) || !bytes.Contains(out, []byte("PASS 16 MiB")) {
			failed = true
			return string(out) + "\nСТОП. Не выключайте и не повторяйте запись."
		}
		lastMenu = ""
		bootResult = "pending"
		if strings.HasSuffix(word, "-RESTORE-A") {
			verifiedBIOS.Store("A")
		} else if strings.HasSuffix(word, "-FIX-B") {
			verifiedBIOS.Store("B")
		}
		return string(out)
	}
	if op == "menu-check" && owner != "" {
		menuStatus()
		return "Проверка меню завершена. Запись не выполнялась."
	}
	if (op == "menu-enable" || op == "menu-restore" || op == "menu-disable") && owner != "" {
		return menuCommand(op,data)
	}
	if (op == "poweroff" || op == "reboot" || op == "setup") && owner != "" {
		if op == "setup" && (bootResult == "pending" || !setupAvailable()) {
			return "Прямой вход в BIOS недоступен."
		}
		cmd, msg := syscall.LINUX_REBOOT_CMD_POWER_OFF, "Выключение. Уберите флешку только после остановки."
		if op == "reboot" {
			cmd, msg = syscall.LINUX_REBOOT_CMD_RESTART, "Перезагрузка устройства."
		}
		if dev != "" && syscall.Unmount(volume, 0) != nil {
			return "USB занят, действие отменено"
		}
		if op == "setup" {
			if !firmwareSetup(true) {
				if dev != "" {
					dev = ""
					storage = mountStore()
				}
				return "Не удалось подтвердить вход в BIOS. Перезагрузка отменена."
			}
			cmd, msg = syscall.LINUX_REBOOT_CMD_RESTART, "Перезагрузка в BIOS."
		}
		stop = true
		go func() {
			time.Sleep(3 * time.Second)
			syscall.Sync()
			syscall.Reboot(cmd)
		}()
		return msg
	}
	if op == "status" {
		return status()
	}
	if op == "bios" {
		out, err := exec.Command("/bin/n100-live", "rtc-info").CombinedOutput()
		if err != nil {
			return "RTC NVMEM не подтверждён. Запись запрещена."
		}
		return string(out)
	}
	if op == "test" {
		// Keep the first persistence marker. Subsequent tests use a fresh file.
		path := "test"
		if good(volume + "/test") {
			path += "-" + token()
		}
		if e := persist(path, []byte(digest([]byte(text("/build-id"))))); e != nil {
			return "СТОП " + e.Error()
		}
		if path != "test" {
			if e := os.Remove(volume + "/" + path); e != nil {
				return "USB: " + e.Error()
			}
		}
		return "USB sync + SHA-256 OK"
	}
	if op == "model" || op == "cycle" || op == "cycle-a" {
		d, e := os.MkdirTemp("/tmp", "lab")
		if e != nil {
			return e.Error()
		}
		defer os.RemoveAll(d)
		c := exec.Command("/bin/n100-live", "bios-model", d+"/test.cmtest")
		if op != "model" {
			if len(data) != 4096 {
				return "Нужен эталон A, 4096 байт"
			}
			if os.WriteFile(d+"/A", data, 0600) != nil {
				return "Ошибка RAM"
			}
			mode, words := "fd-simulate", "RESTORE-A\nFIX-B\n"
			if op == "cycle-a" {
				mode += "-a"
				words = "FIX-B\nRESTORE-A\n"
			}
			c = exec.Command("/bin/n100-live", mode, d+"/spi", d+"/A")
			c.Stdin = strings.NewReader(words)
		}
		out, e := c.CombinedOutput()
		if e != nil {
			return "СТОП " + string(out)
		}
		if op == "cycle" && ready() {
			p := d + "/spi/nas/before-b.nsr"
			if b, e := os.ReadFile(p); e == nil && len(b) == 16777321 && b[8] == 7 && digest(b[:len(b)-64]) == string(b[len(b)-64:]) {
				if e := persist("simulation.nsr", b); e == nil {
					out = append(out, []byte("Модель .nsr на USB: SHA-256 OK")...)
				} else {
					out = append(out, []byte("Модель .nsr не сохранена: "+e.Error())...)
				}
			}
		}
		return "МОДЕЛЬ OK\n" + string(out)
	}
	if owner == "" || !(op == "fix" || op == "restore" || op == "backup") {
		return "Команда отклонена"
	}
	if !ready() {
		return "Нет проверенного USB Live"
	}
	setProgress(owner, "prepare")
	defer setProgress("", "")
	c := exec.Command("/bin/n100-live", op)
	pipe, e := c.StdinPipe()
	if e != nil {
		return e.Error()
	}
	out, e := c.StdoutPipe()
	if e != nil {
		return e.Error()
	}
	c.Stderr = c.Stdout
	if c.Start() != nil {
		return "Ошибка запуска"
	}
	r := bufio.NewReader(out)
	var msg bytes.Buffer
	for {
		line, err := r.ReadString('\n')
		observeBIOS(line)
		collectLine(owner, line, &msg)
		word := "N100-FD-COLD-POWER-STABLE-SATA-WARNING-"
		if op == "fix" {
			word += "FIX-B"
		} else {
			word += "RESTORE-A"
		}
		if op != "backup" && strings.TrimSpace(line) == "Введите точно / Confirm: "+word {
			task = &pending{owner, word, token(), pipe, c, r, time.Now().Add(2 * time.Minute)}
			return msg.String() + "\nCONFIRM-" + task.nonce
		}
		if err != nil {
			break
		}
	}
	pipe.Close()
	if c.Wait() != nil {
		return "СТОП " + msg.String()
	}
	if op == "fix" && strings.Contains(msg.String(), "\nУже исправлено\n") {
		verifiedBIOS.Store("B")
	}
	return msg.String()
}

// The display socket can only request a fresh view.
func terminal(c net.Conn) {
	defer c.Close()
	s := bufio.NewScanner(c)
	for s.Scan() && s.Text() == "home" {
		fmt.Fprintln(c, home())
		fmt.Fprintln(c, ".")
	}
}

func main() {
	if len(os.Args) != 2 {
		return
	}
	switch os.Args[1] {
	case "check":
		dev = text("/run/dev")
		if !ready() {
			os.Exit(1)
		}
		s, _ := filepath.EvalSymlinks("/sys/class/block/" + filepath.Base(dev))
		fmt.Println(dev, s, text(filepath.Dir(s)+"/diskseq"), text("/build-id"))
		return
	case "screen":
		screen()
		return
	case "serve":
	default:
		return
	}
	storage = mountStore()
	fmt.Println(english(storage))
	if dev != "" {
		if os.WriteFile("/run/dev", []byte(dev), 0600) != nil {
			panic("dev")
		}
	}
	checkBoot()
	l, e := net.Listen("unix", "/run/live.sock")
	if e != nil {
		panic(e)
	}
	go func() {
		for {
			time.Sleep(time.Second)
			if gate.TryLock() {
				if task != nil && time.Now().After(task.deadline) {
					expiredOwner = task.owner
					abort()
				}
				gate.Unlock()
			}
		}
	}()
	go network()
	for {
		c, e := l.Accept()
		if e == nil {
			go terminal(c)
		}
	}
}
