package main

import (
	_ "embed"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"time"
)

//go:embed panel.html
var page string
var auth sync.Mutex
var session, next string
var retryAt time.Time
var failures int

func webCookie(id string) *http.Cookie {
	return &http.Cookie{Name: "nsr-live", Value: id, HttpOnly: true, Path: "/", SameSite: http.SameSiteStrictMode}
}

const initialPassword = "recovery"

// Пароль панели совпадает с начальным паролем root в одноразовой системе.
func verifyLogin(data []byte) bool {
	var in struct{ User, Password string }
	return json.Unmarshal(data, &in) == nil && in.User == "root" && in.Password == initialPassword
}

var lan *net.IPNet

const panelPort = ":3333"

// Exact file IDs only. Never accept a path or substitute a newer copy.
var copyName = regexp.MustCompile(`^(backup|original|restore|again)(-[0-9]{6})?$|^simulation$`)

func copyRole(id string) string {
	if !copyName.MatchString(id) {
		return ""
	}
	role, _, _ := strings.Cut(id, "-")
	return role
}

func listCopies(w http.ResponseWriter, r *http.Request) {
	c, err := r.Cookie("nsr-live")
	if err != nil || c.Value == "" || r.Header.Get("X-Lang") != "both" {
		http.Error(w, "Session", 403)
		return
	}
	if !auth.TryLock() {
		http.Error(w, "Busy", 409)
		return
	}
	defer auth.Unlock()
	if session != c.Value {
		http.Error(w, "Session", 403)
		return
	}
	if !gate.TryLock() {
		http.Error(w, "Busy", 409)
		return
	}
	defer gate.Unlock()
	if task == nil && r.URL.Path == "/overview" {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		json.NewEncoder(w).Encode(overviewData())
		return
	}
	if task != nil || !ready() {
		http.Error(w, "Unavailable", 409)
		return
	}
	entries, err := os.ReadDir(volume)
	if err != nil {
		http.Error(w, "USB", 503)
		return
	}
	out := []map[string]string{}
	for _, entry := range entries {
		id, ok := strings.CutSuffix(entry.Name(), ".nsr")
		role := copyRole(id)
		if !ok || role == "" || !entry.Type().IsRegular() {
			continue
		}
		b := exactBackup(id)
		if role == "backup" && b != nil && b[8] == 9 {
			out = append(out, map[string]string{"role": role, "file": entry.Name(), "state": "N150"})
			continue
		}
		if b == nil || (role == "simulation" && b[8] != 7) || (role != "simulation" && b[8] != 4) {
			continue
		}
		state := ""
		switch digest(b[41 : 41+4096]) {
		case "1c893a3108aae0d358ff3cd54335dd2fad3e1938d8102ab83ffa8663753ce6b4":
			state = "A"
		case "e4e00a310f44712527731c6537bfdc021b84b149bc488a17c74f1f1b24ed7178":
			state = "B"
		}
		out = append(out, map[string]string{"role": role, "file": entry.Name(), "state": state})
	}
	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(out)
}

func panel(w http.ResponseWriter, r *http.Request) {
	// One operation, two renderings. Changing language never resubmits a command.
	reply := func(code int, msg string) {
		if code == http.StatusOK {
			w.Header().Set("X-BIOS-State", biosState())
		}
		if r.Header.Get("X-Lang") == "both" {
			w.Header().Set("Content-Type", "application/json; charset=utf-8")
			w.WriteHeader(code)
			json.NewEncoder(w).Encode(map[string]string{"ru": msg, "en": english(msg)})
			return
		}
		if r.Header.Get("X-Lang") == "en" {
			msg = english(msg)
		}
		if code != http.StatusOK {
			http.Error(w, msg, code)
			return
		}
		w.Header().Set("Content-Type", "text/plain; charset=utf-8")
		fmt.Fprint(w, msg)
	}
	remote, _, _ := net.SplitHostPort(r.RemoteAddr)
	host := r.Host
	if !lan.Contains(net.ParseIP(remote)) || (host != addr+panelPort && host != "nas-recovery.local"+panelPort) {
		reply(403, "LAN")
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Referrer-Policy", "no-referrer")
	w.Header().Set("Content-Security-Policy", "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
	if r.Method == "GET" {
		switch r.URL.Path {
		case "/":
			w.Header().Set("Content-Type", "text/html; charset=utf-8")
			fmt.Fprint(w, page)
		case "/progress":
			c, err := r.Cookie("nsr-live")
			if err == nil && r.Header.Get("X-Live") == "1" {
				if stage := currentStage(c.Value); stage != "" {
					w.Header().Set("Content-Type", "text/plain; charset=utf-8")
					fmt.Fprint(w, stage)
					return
				}
			}
			w.WriteHeader(http.StatusNoContent)
		case "/copies", "/overview":
			listCopies(w, r)
		case "/status":
			reply(200, operation("", "status", nil))
		default:
			http.NotFound(w, r)
		}
		return
	}
	if r.Method != "POST" || r.Header.Get("Origin") != "http://"+host || r.Header.Get("X-Live") != "1" || r.URL.RawQuery != "" {
		reply(403, "Origin")
		return
	}
	data, e := io.ReadAll(http.MaxBytesReader(w, r.Body, 4096))
	if e != nil {
		reply(413, "Size")
		return
	}
	if !auth.TryLock() {
		reply(409, "Busy")
		return
	}
	defer auth.Unlock()
	op := strings.TrimPrefix(r.URL.Path, "/")
	if op == "login" {
		if time.Now().Before(retryAt) {
			reply(429, "Подождите перед повторным входом")
			return
		}
		if !gate.TryLock() {
			reply(409, "Занято")
			return
		}
		defer gate.Unlock()
		if task != nil {
			reply(409, "Дождитесь завершения операции")
			return
		}
		if !verifyLogin(data) {
			failures = min(failures+1, 6)
			retryAt = time.Now().Add(time.Second << (failures - 1))
			reply(403, "Вход отклонён")
			return
		}
		failures = 0
		lastMenu = ""
		session = token()
		http.SetCookie(w, webCookie(session))
	} else {
		c, err := r.Cookie("nsr-live")
		if err != nil || session == "" || c.Value != session || (op != "resume" && (next == "" || r.Header.Get("X-Once") != next)) {
			reply(403, "Сеанс отсутствует или запрос устарел")
			return
		}
		if op == "logout" {
			if !gate.TryLock() {
				reply(409, "Занято")
				return
			}
			defer gate.Unlock()
			result := ""
			if task != nil && task.owner == session {
				result = abort() + "\n"
			}
			session, next = "", ""
			c := webCookie("")
			c.MaxAge = -1
			http.SetCookie(w, c)
			reply(200, result+"Вы вышли из панели")
			return
		}
	}
	next = token()
	w.Header().Set("X-Once", next)
	if op == "login" || op == "resume" {
		w.Header().Set("X-BIOS-State", biosState())
		if r.Header.Get("X-Lang") == "both" {
			w.Header().Set("Content-Type", "application/json; charset=utf-8")
			json.NewEncoder(w).Encode(map[string]string{
				"ru": "Вход выполнен", "en": english("Вход выполнен"), "sshPassword": initialPassword,
			})
			return
		}
		reply(200, "Вход выполнен")
		return
	}
	if strings.HasPrefix(op, "download-") {
		name := strings.TrimPrefix(op, "download-")
		if !gate.TryLock() {
			reply(409, "Busy")
			return
		}
		defer gate.Unlock()
		if task == nil && copyRole(name) != "" {
			if b := exactBackup(name); b != nil {
				w.Header().Set("Content-Type", "application/octet-stream")
				w.Write(b)
				return
			}
		}
		reply(404, "Копия недоступна")
		return
	}
	reply(200, operation(session, op, data))
}

func network() {
	for {
		list, _ := net.Interfaces()
		for _, n := range list {
			if !strings.HasPrefix(n.Name, "eth") {
				continue
			}
			ips, _ := n.Addrs()
			for _, a := range ips {
				ip, l, e := net.ParseCIDR(a.String())
				if e != nil || ip.To4() == nil || !ip.IsPrivate() {
					continue
				}
				ones, _ := l.Mask.Size()
				if ones < 8 {
					continue
				}
				gate.Lock()
				addr = ip.String()
				lan = l
				startSSH(ip, l)
				gate.Unlock()
				go mdns(&n, ip)
				listener, err := net.Listen("tcp4", addr+panelPort)
				if err != nil {
					panelAddress.Store("Could not start the web panel on port 3333.")
					return
				}
				url := "http://" + addr + panelPort
				panelAddress.Store("Open the web panel in a browser on the same network:\n\n  \033[1;32m" + url + "\033[0m\n  http://nas-recovery.local" + panelPort + "\n\n  " + sshStatus)
				fmt.Println("Panel", url)
				go shortcut()
				s := &http.Server{Handler: http.HandlerFunc(panel), ReadTimeout: 10 * time.Second, IdleTimeout: 30 * time.Second, MaxHeaderBytes: 8192}
				fmt.Println(s.Serve(listener))
				panelAddress.Store("The web service has stopped.")
				return
			}
		}
		time.Sleep(time.Second)
	}
}

// Старый адрес открывает ту же панель. Сохранить выбранное имя для сеанса.
func shortcut() {
	redirect := func(w http.ResponseWriter, r *http.Request) {
		remote, _, _ := net.SplitHostPort(r.RemoteAddr)
		if r.Method != "GET" || r.URL.Path != "/" || !lan.Contains(net.ParseIP(remote)) || (r.Host != addr && r.Host != "nas-recovery.local") {
			http.NotFound(w, r)
			return
		}
		http.Redirect(w, r, "http://"+r.Host+panelPort+"/", http.StatusFound)
	}
	s := &http.Server{Addr: addr + ":80", Handler: http.HandlerFunc(redirect), ReadTimeout: 5 * time.Second, IdleTimeout: 10 * time.Second}
	fmt.Println(s.ListenAndServe())
}

func mdns(n *net.Interface, ip net.IP) {
	group := &net.UDPAddr{IP: net.IPv4(224, 0, 0, 251), Port: 5353}
	sock, e := net.ListenMulticastUDP("udp4", n, group)
	if e != nil {
		return
	}
	defer sock.Close()
	raw, err := sock.SyscallConn()
	if err != nil {
		return
	}
	raw.Control(func(fd uintptr) {
		var v [4]byte
		copy(v[:], ip.To4())
		syscall.SetsockoptInet4Addr(int(fd), syscall.IPPROTO_IP, syscall.IP_MULTICAST_IF, v)
		syscall.SetsockoptInt(int(fd), syscall.IPPROTO_IP, syscall.IP_MULTICAST_TTL, 255)
	})
	name := "\x0cnas-recovery\x05local\x00"
	answer := append([]byte{0, 0, 132, 0, 0, 0, 0, 1, 0, 0, 0, 0}, name...)
	answer = append(answer, 0, 1, 128, 1, 0, 0, 0, 60, 0, 4)
	answer = append(answer, ip.To4()...)
	b := make([]byte, 1500)
	for {
		size, src, e := sock.ReadFromUDP(b)
		if e != nil {
			return
		}
		idx := 12 + len(name)
		if !lan.Contains(src.IP) || size < idx+4 || b[2]&128 != 0 || !strings.EqualFold(string(b[12:idx]), name) {
			continue
		}
		q := binary.BigEndian.Uint16(b[idx:])
		if q == 1 || q == 255 {
			if src.Port != 5353 || b[idx+2]&128 != 0 {
				copy(answer, b[:2])
				sock.WriteToUDP(answer, src)
			} else {
				answer[0] = 0
				answer[1] = 0
				sock.WriteToUDP(answer, group)
			}
		}
	}
}
