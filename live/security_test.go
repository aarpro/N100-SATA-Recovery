package main

import (
	"bufio"
	"bytes"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestAdmission(t *testing.T) {
	_, lan, _ = net.ParseCIDR("192.168.3.0/24")
	addr = "192.168.3.3"
	session, next = token(), token()
	const host = "nas-recovery.local:3333"
	run := func(origin, name, remote, once, authKey string) int {
		r := httptest.NewRequest("POST", "http://"+name+"/bios", nil)
		r.RemoteAddr = remote + ":9090"
		r.Header.Set("Origin", origin)
		r.Header.Set("X-Live", "1")
		r.Header.Set("X-Once", once)
		r.AddCookie(&http.Cookie{Name: "nsr-live", Value: authKey})
		w := httptest.NewRecorder()
		panel(w, r)
		return w.Code
	}
	original := next
	for _, bad := range [][]string{
		{"http://nas-recovery.local", host, "192.168.3.4", original, session},
		{"http://nas-recovery.local:443", "nas-recovery.local:443", "192.168.3.4", original, session},
		{"http://foreign", host, "192.168.3.4", original, session},
		{"http://" + host, "foreign", "192.168.3.4", original, session},
		{"http://" + host, host, "192.168.5.4", original, session},
		{"http://" + host, host, "192.168.3.4", original, ""},
		{"http://" + host, host, "192.168.3.4", "", session},
	} {
		if run(bad[0], bad[1], bad[2], bad[3], bad[4]) != 403 {
			t.Fatal("fail open")
		}
	}
	for _, want := range []int{200, 403} {
		if run("http://"+host, host, "192.168.3.4", original, session) != want {
			t.Fatal("replay")
		}
	}
	session = ""
	if run("http://"+host, host, "192.168.3.4", next, session) != 403 {
		t.Fatal("logged out")
	}
}
func TestExclusive(t *testing.T) {
	gate.Lock()
	if operation("a", "fix", nil) != "Занято" {
		t.Fatal("parallel")
	}
	gate.Unlock()
	task = &pending{owner: "a", nonce: token(), deadline: time.Now().Add(time.Minute)}
	defer func() { task = nil }()
	if operation("b", "CONFIRM-"+task.nonce, nil) != "Занято" || !strings.Contains(operation("a", "CONFIRM-stale", nil), "подтверждение") {
		t.Fatal("wrong owner or stale ticket")
	}
}
func TestNoRawHardwareCommands(t *testing.T) {
	for _, op := range []string{"ssh", "bios-enable", "descriptor", "fix-b", "restore-nsr", "CONFIRM-unused", "restore-a", "/bin/sh"} {
		if operation("owner", op, nil) != "Команда отклонена" {
			t.Fatal(op)
		}
	}
}

func TestWebCredentials(t *testing.T) {
	c := webCookie(token())
	if !c.HttpOnly || c.Secure || c.SameSite != http.SameSiteStrictMode || c.Path != "/" || c.Domain != "" || !c.Expires.IsZero() || c.MaxAge != 0 {
		t.Fatal("cookie scope")
	}
	if !verifyLogin([]byte(`{"user":"root","password":"recovery"}`)) {
		t.Fatal("login")
	}
	for _, bad := range []string{"", "{}", `{"user":"Root","password":"recovery"}`, `{"user":"root","password":"Recovery"}`, `{"user":"root","password":"recovery "}`} {
		if verifyLogin([]byte(bad)) {
			t.Fatal("login accepted")
		}
	}
}

func TestSSHLocalSubnet(t *testing.T) {
	_, local, _ := net.ParseCIDR("192.168.3.0/24")
	if !sshPeer(net.ParseIP("192.168.3.10"), local) {
		t.Fatal("local SSH peer refused")
	}
	for _, ip := range []string{"192.168.4.10", "203.0.113.1", "::1", "fd00::1"} {
		if sshPeer(net.ParseIP(ip), local) {
			t.Fatal("non-local SSH peer", ip)
		}
	}
	_, broad, _ := net.ParseCIDR("192.0.0.0/8")
	if sshPeer(net.ParseIP("192.0.2.1"), broad) {
		t.Fatal("public peer inside a broad subnet")
	}
}

func TestDownloadIDs(t *testing.T) {
	for _, bad := range []string{"../backup", "backup-01", "restore-1234567", "simulation-000001", "backup.nsr", "other", "backup/../restore"} {
		if copyRole(bad) != "" {
			t.Fatal("invalid download name accepted", bad)
		}
	}
}

func TestPrivateProgress(t *testing.T) {
	_, lan, _ = net.ParseCIDR("192.168.3.0/24")
	owner := token()
	// A real POST owns both locks throughout the hardware operation.
	auth.Lock()
	defer auth.Unlock()
	gate.Lock()
	defer gate.Unlock()
	defer setProgress("", "")
	poll := func(cookie, header, want string) {
		t.Helper()
		r := httptest.NewRequest("GET", "http://nas-recovery.local:3333/progress", nil)
		r.RemoteAddr = "192.168.3.4:8899"
		r.Header.Set("X-Live", header)
		if cookie != "" {
			r.AddCookie(webCookie(cookie))
		}
		w := httptest.NewRecorder()
		panel(w, r)
		if w.Body.String() != want || (want == "" && w.Code != 204) || (want != "" && w.Code != 200) {
			t.Fatal("progress", w.Code, w.Body.String())
		}
	}
	var msg bytes.Buffer
	for _, stage := range []string{"read1", "read2", "save", "check", "recheck", "write", "verify", "journal"} {
		collectLine(owner, "@NSR:"+stage+"\n", &msg)
		poll(owner, "1", stage)
		poll(token(), "1", "")
		poll("", "1", "")
		poll(owner, "", "")
	}
	if msg.Len() != 0 {
		t.Fatal("stage leaked into output")
	}
	r := bufio.NewReader(strings.NewReader("notice\n@NSR:write\n@NSR:verify\nOK SHA256=abc"))
	out, err := finalOutput(owner, r)
	if err != nil || string(out) != "notice\nOK SHA256=abc" {
		t.Fatal(string(out), err)
	}
	poll(owner, "1", "verify")
	setProgress("", "")
	poll(owner, "1", "")
}
