"""Проверка загрузки только на временной копии IMG, без проброса устройств."""
from check_font import check_monitor, READY, FORBIDDEN
import base64
import hashlib
import struct
import json
import secrets
import http.client
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit, parse_qs


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def check_ssh_password(root, boot, password, view):
    # Only loopback forwarding to the guest. Obtain the fingerprint from the
    # trusted serial screen before sending credentials, not via HTTP.
    known = root / ("known-" + boot)
    scanned = subprocess.run(["ssh-keyscan", "-T", "15", "-p", "19447", "-t", "ed25519",
                              "127.0.0.1"], capture_output=True, timeout=30)
    keys = [line for line in scanned.stdout.splitlines() if not line.startswith(b"#") and line.strip()]
    require(scanned.returncode == 0 and len(keys) == 1, "SSH autostart")
    fields = keys[0].split()
    require(len(fields) == 3 and fields[1] == b"ssh-ed25519", "SSH key type")
    fp = base64.b64encode(hashlib.sha256(base64.b64decode(fields[2])).digest()).rstrip(b"=")
    require(b"SSH root@10.0.2.15:22 SHA256:" + fp in view, "SSH server fingerprint")
    known.write_bytes(keys[0] + b"\n")
    ask = root / ("ask-" + boot)
    ask.write_text('#!/bin/sh\nprintf "%s\\n" "$LIVE_TEST_PASSWORD"\n')
    ask.chmod(0o700)

    def connect(secret, diagnostic=False, probe=None):
        env = {"PATH": os.environ["PATH"], "LC_ALL": "C"}
        args = ["ssh", "-F", "/dev/null", "-p", "19447", "-oConnectTimeout=15",
                "-oIdentityAgent=none", "-oIdentitiesOnly=yes", "-oStrictHostKeyChecking=yes",
                "-oGlobalKnownHostsFile=/dev/null", "-oUserKnownHostsFile=" + str(known)]
        args += ["-T" if diagnostic or probe else "-tt", "-oNumberOfPasswordPrompts=1",
                 "-oPreferredAuthentications=password", "-oPubkeyAuthentication=no"]
        env.update(DISPLAY=":0", SSH_ASKPASS=str(ask), SSH_ASKPASS_REQUIRE="force",
                   LIVE_TEST_PASSWORD=secret, TERM="xterm")
        args += ["root@127.0.0.1", "echo LIVE-UID=$(id -u); uname -s; echo LIVE-SHELL=$SHELL"]
        if probe:
            args[-1] = ("set -e; /bin/live check; cat >/tmp/fat-probe; chmod 700 /tmp/fat-probe; "
                        "/tmp/fat-probe; rm /tmp/fat-probe")
            return subprocess.run(args, input=probe, capture_output=True, timeout=180,
                                  start_new_session=True, env=env)
        # A forced PTY treats immediate EOF on /dev/null as a hangup.
        # Keep the input open as an interactive terminal does until the shell exits.
        if diagnostic:
            args[-1] = "id; ls -l /dev/ptmx /dev/pts; tail -n 10 /run/ssh-last.log"
        else:
            args[-1] = "test -t 0 || exit 3; " + args[-1]
        r, w = os.pipe()
        try:
            return subprocess.run(args, stdin=r, capture_output=True,
                                  timeout=60, start_new_session=True, env=env)
        finally:
            os.close(w)
            os.close(r)

    def shell_ok(result):
        lines = result.stdout.splitlines()
        checks = [result.returncode == 0, b"LIVE-UID=0" in lines, b"Linux" in lines,
                  b"LIVE-SHELL=/bin/sh" in lines]
        if not all(checks):
            print("SSH shell checks (exit, uid, kernel, shell)", checks, "status", result.returncode)
        return all(checks)

    denied = connect(secret=secrets.token_hex(16))
    require(denied.returncode == 255 and b"Permission denied" in denied.stderr, "SSH wrong password")
    result = connect(secret=password)
    if not shell_ok(result):
        print("SSH PTY", result.returncode, result.stdout[-300:], result.stderr[-300:])
        diag = connect(secret=password, diagnostic=True)
        print("SSH non-PTY diagnostics", diag.returncode, diag.stdout[-900:], diag.stderr[-300:])
        raise RuntimeError("SSH root password and terminal before web login")
    if boot == "UEFI" and os.getenv("NSR_FAT_PROBE"):
        probe = Path(os.environ["NSR_FAT_PROBE"]).read_bytes()
        test = connect(password, probe=probe)
        if test.returncode != 0 or b"NSR-FAT-OK" not in test.stdout:
            raise RuntimeError(("FAT32 test", test.returncode, test.stdout[-250:], test.stderr[-400:]))
        print("FAT32 NSR OK · verified 16 MiB, case-insensitive collision refused")
    print(boot, "SSH password OK · pinned host, wrong password refused, root shell and PTY")


def check_actions(browser, html):
    # Separate page with every request intercepted. No write can reach the VM.
    page = browser.new_page(viewport={"width": 1050, "height": 900})
    stub = "Копия проверена / verified Corrected PI=n/a SHA256=" + "a"*64
    warning = "Внимание! Обнаружены SATA-диски. После перезапуска доступность второго порта может измениться."
    commands = []
    menu = "idle"
    pending = []
    state = status_state = ""
    # Distinct from words in the English title and project name.
    mock_password = "ssh-test-" + secrets.token_hex(12)
    cpu = "N100"
    drives = [dict(Port=1, Model="Private <sample>", Bytes=10**13)]
    boot_check = "restored"
    mask = "03"

    def check_state(code):
        page.wait_for_selector("#backup:enabled")
        for value, button in (("A", "#restore"), ("B", "#fix")):
            require(page.is_visible("#option-" + value.lower() + " .badge") == (value == code),
                    "current BIOS badge " + value)
            require(page.is_disabled(button) == (value == code), "BIOS action " + button)
            require(page.locator(button).evaluate("b => getComputedStyle(b).cursor") ==
                    ("default" if value == code else "pointer"), "idle cursor " + button)

    def respond(route):
        op = route.request.url.rsplit("/", 1)[-1]
        if op == "":
            return route.fulfill(content_type="text/html; charset=utf-8", body=html)
        if op == "overview":
            return route.fulfill(json=dict(drives=drives,
                                           free=178*1024**2, check=boot_check,setup=True,menu=menu,
                                           links=[dict(Port=1,Speed="6.0",Errors=1,Reconnects=2,Observed=True)]))
        if op == "copies":
            return route.fulfill(json=[dict(role="backup", state="B", file="backup.nsr")])
        if route.request.method == "POST":
            commands.append(op)
        if op == "resume":
            return route.fulfill(headers={"X-BIOS-State": state}, json={"sshPassword": mock_password})
        if op == "progress" and route.request.method == "GET" and route.request.headers.get("x-live") == "1":
            return route.fulfill(body="read1")
        if op in ("backup", "cancel"):
            pending.append(route)
            return
        ru = {
            "status": f"N100 SATA Recovery • 192.0.2.1\nUSB Live · FAT32 · раздел копий доступен\nIntel {cpu} · AHCI PI=0x{mask}\nBoard HCN100-MI2",
            "menu-check": "Проверка меню завершена. Запись не выполнялась.",
            "restore": stub + "\n" + warning + "\nCONFIRM-" + "f"*48,
        }.get(op, "OK")
        route.fulfill(headers={"X-BIOS-State": status_state if op == "status" else state},
                      json={"ru": ru, "en": "OK"})

    page.route("**/*", respond)
    page.emulate_media(color_scheme="dark")
    page.goto("http://panel.invalid/")
    require(page.input_value("#lang") == "en", "default English panel")
    def check_theme(mode):
        require(page.get_attribute("html", "data-theme") == mode, "theme " + mode)
        require(page.is_visible("#theme " + (".sun" if mode == "dark" else ".moon")), "theme icon")
        require(page.evaluate("getComputedStyle(document.documentElement).colorScheme") == mode, "native fields")
    check_theme("dark")
    require(page.get_attribute("#theme", "aria-label") == "Switch to light theme", "English theme button")
    page.click("#theme")
    check_theme("light")
    page.select_option("#lang", "ru")
    page.wait_for_selector("#ssh-login")
    require(page.inner_text("#ssh-password") == mock_password, "SSH password on resume")
    require(page.get_attribute("#theme", "aria-label") == "Включить тёмную тему", "Russian theme button")
    page.click("#theme")
    check_theme("dark")
    check_state("")  # A visible SATA mask and an old backup do not identify the current BIOS.
    require(page.is_visible("#restart") and page.is_hidden("#menu-action"), "device controls")
    require("6 Гбит/с" in page.inner_text("#drives") and "Повторных подключений 2" in page.inner_text("#drives"),"link speed and events")
    require("контакты" in page.inner_text("#hint"),"unstable link guidance")
    require(page.locator(".ver").get_attribute("href").endswith("/releases"),"project link")
    page.click("#menu summary")
    require(page.is_visible("#setup") and page.is_hidden("#menu-action"),"no unverified action")
    for menu, label in (("forms", "Crb Advanced"), ("rtc-missing", "cmos_nvram0"), ("manual fake", "0x00"), ("enable fake", "Перед включением")):
        page.click("#menu-check")
        page.locator("#menu-note").filter(has_text=label).wait_for()
        check_state("")
        if menu.startswith("manual"):
            require("Расширенное меню включено" in page.inner_text("#menu-state"), "already enabled without USB backup")
            for language, caption in (("ru","Отключить расширенное меню"),("en","Disable advanced menu")):
                page.select_option("#lang",language)
                require(page.inner_text("#menu-action")==caption,"localized disable button")
                messages = []
                def cancel_disable(dialog):
                    messages.append(dialog.message)
                    dialog.dismiss()
                page.once("dialog",cancel_disable)
                page.click("#menu-action")
                require(len(messages)==1 and all(x in messages[0] for x in (caption,"menu.cm01","0x6F","0x5A","0x00")),
                        "disable warning and cancellation")
            page.select_option("#lang","ru")
            page.once("dialog",lambda dialog: dialog.accept())
            page.click("#menu-action")
            page.wait_for_selector("#backup:enabled")
            require(commands.count("menu-disable")==1, "one explicit disable request")
        require(page.is_visible("#menu-firmware") == (menu!="forms"), "firmware vs RTC")
        require(page.is_visible("#menu-action") == menu.startswith(("enable","manual")), "verified BIOS controls")
    page.select_option("#lang", "en")
    require("Enable advanced menu" in page.inner_text("#menu-action"),"English BIOS controls")
    page.select_option("#lang", "ru")
    page.once("dialog", lambda dialog: dialog.dismiss())
    page.click("#menu-action")
    page.click("#menu summary")
    require("восстановлен" not in page.inner_text("#boot-check"), "success without descriptor")
    require("Порт 1" in page.inner_text("#drives") and "10 ТБ" in page.inner_text("#drives")
            and "<sample>" in page.inner_text("#drives"), "port, model and capacity")
    require("178 МиБ" in page.inner_text("#space"), "free space")
    page.click("#backup")
    page.wait_for_selector("#progress")
    page.locator("#stage").filter(has_text="Чтение BIOS").wait_for()
    page.click("#theme")
    check_theme("light")
    require(page.is_visible("#progress") and page.is_disabled("#fix"), "theme toggle while busy")
    require(len(pending) == 1, "one pending backup")
    state = "B"
    pending.pop().fulfill(headers={"X-BIOS-State": state}, json={"ru": stub, "en": "OK"})
    page.wait_for_selector("#option-b .badge")
    page.wait_for_selector("#progress", state="hidden")
    check_state("B")
    require("backup.nsr" in page.inner_text("#files"), "named USB backup")
    require("восстановлен" in page.inner_text("#boot-check"), "verified boot result")
    require(page.is_hidden("#success"), "one drive cannot confirm both drives")
    page.evaluate("document.execCommand = () => false")
    page.click("#report")
    page.wait_for_selector("#report-text")
    report = page.input_value("#report-text")
    require("AHCI PI 0x03" in report and "SATA B" in report and
            not any(x in report for x in ("192.0.2.1", "root", mock_password, "Private", "backup.nsr", "SHA256")),
            "safe report fallback")
    page.evaluate("document.execCommand = cmd => cmd === 'copy'")
    page.click("#report")
    require(page.is_hidden("#report-text") and "скопирован" in page.inner_text("#report-note"), "copy report")
    page.click("#restore")
    page.wait_for_selector("#attached")
    page.click("#theme")
    check_theme("dark")
    require(page.is_hidden("#progress"), "progress during confirmation")
    require(page.is_enabled("#confirm") and page.is_visible("#rollback-warning"), "non-blocking warning")
    require(page.inner_text("body").count("Обнаружены SATA-диски") == 1, "one warning")
    page.select_option("#lang", "en")
    require("SATA drives detected" in page.inner_text("#attached"), "warning language")
    page.click('[data-op="cancel"]')
    page.wait_for_selector("#progress")
    require(page.inner_text("#stage") == "Cancelling operation…", "cancel progress EN")
    require(page.locator("#refresh").evaluate("b => getComputedStyle(b).cursor") == "wait", "busy cursor")
    page.select_option("#lang", "ru")
    page.wait_for_function("() => document.getElementById('elapsed').textContent !== '0:00'")
    require(page.inner_text("#stage") == "Отмена операции…", "cancel progress RU")
    require(len(pending) == 1, "one pending cancellation")
    pending.pop().fulfill(headers={"X-BIOS-State": state},
                          json={"ru": "Отменено до записи.", "en": "Cancelled before writing."})
    page.wait_for_selector("#progress", state="hidden")
    check_state("B")
    require("Отменено до записи" in page.inner_text("#out"), "cancellation completed")
    require(commands == ["resume"] + ["menu-check"]*3 + ["menu-disable","menu-check","backup","restore","cancel"], "unexpected request")
    # Reload restores only the verified state returned by the service for this boot.
    page.emulate_media(color_scheme="light")
    for state in ("B", "A", ""):
        page.reload()
        check_theme("dark")
        check_state(state)
    for status_state in ("A", "B", ""):
        page.click("#refresh")
        check_state(status_state)
    require(commands[9:] == ["resume"] * 3, "reload or refresh repeated a command")
    # Intercept window.open locally. Never contact GitHub in tests.
    def draft(button):
        page.evaluate("window.issueArgs = null")
        page.click(button)
        url, target, flags = page.evaluate("window.issueArgs")
        parts = urlsplit(url)
        fields = parse_qs(parts.query)
        require(parts.scheme == "https" and parts.netloc == "github.com" and
                parts.path == "/aarpro/N100-SATA-Recovery/issues/new" and
                target == "_blank" and flags == "noopener,noreferrer", "GitHub destination")
        require(set(fields) == {"template","title","result"} and
                not any(x in str(fields) for x in ("192.0.2.1","Private","root",mock_password,"backup.nsr")),
                "GitHub issue contains only allowed fields")
        return {k: v[0] for k,v in fields.items()}

    drives.append(dict(Port=0, Model="Private", Bytes=10**13))
    for boot_check, status_state, mask in (("pending","B","03"), ("restored","A","03"),
                                           ("restored","B","01"), ("restored","B","03")):
        page.click("#refresh")
        check_state(status_state)
        require(page.is_visible("#success") == (boot_check=="restored" and status_state=="B" and mask=="03"),
                "success requires confirmed boot, correct descriptor and both ports")
    page.evaluate("window.open = (...args) => { window.issueArgs = args }")
    note = "DSM & RAID + 100% #1? Спасибо!"
    for language, template in (("ru","ru-compatibility.yml"), ("en","compatibility.yml")):
        page.select_option("#lang", language)
        ru = language=="ru"
        require(("Подтвердить успех" if ru else "Confirm success") in page.inner_text("#success-send"),
                "localized confirmation")
        page.fill("#success-note","  ")
        fields = draft("#success-send")
        heading = "**Комментарий**" if ru else "**Comment**"
        require(fields["template"]==template and "HCN100-MI2" in fields["title"]
                and ("Успешное" if ru else "confirmed") in fields["title"]
                and ("оба диска" if ru else "Both SATA drives") in fields["result"]
                and "0x01 → 0x03" in fields["result"] and heading not in fields["result"], "empty optional comment")
        page.fill("#success-note",note)
        body = draft("#success-send")["result"]
        require(heading in body and body.endswith(note) and note not in draft("#issue")["result"], "isolated comment")
        page.set_viewport_size({"width":390, "height":844})
        require(page.locator("#success").evaluate("e => e.scrollWidth <= e.clientWidth"),"mobile success card")
    print("GitHub success drafts OK: verified boot, two drives, mobile, RU/EN, optional comment and privacy")
    cpu, state = "N150", "B"
    page.reload()
    page.wait_for_selector("#backup:enabled")
    page.wait_for_function("() => document.querySelector('#boot-check').innerText.includes('Intel N150')")
    require(page.is_visible("#backup") and page.is_hidden("#menu") and page.is_hidden("#repair") and
            page.is_hidden("#success"), "N150 diagnostic controls")
    require(page.is_disabled("#fix") and page.is_disabled("#restore"), "N150 blocks both write buttons")
    page.evaluate("window.open = (...args) => { window.issueArgs = args }")
    for language, template in (("ru","ru-compatibility.yml"), ("en","compatibility.yml")):
        page.select_option("#lang", language)
        fields = draft("#issue")
        require(fields["template"]==template and "Intel N150" in fields["title"]
                and "AHCI PI 0x03" in fields["result"], "localized N150 diagnostics")
    page.close()
    print("Mock panel OK: dark/light, persistence, progress, backup list, disk warning, RU/EN, cancellation, cursor, reload A/B and unknown")


def scenario(root, boot, descriptor, old):
    password = "recovery"
    log = root / ("serial-" + boot)
    args = ["qemu-system-x86_64", "-machine", "q35", "-accel", "tcg", "-cpu", "max",
            "-smp", "2", "-m", "1800", "-display", "none", "-monitor", "none",
            "-qmp", "unix:" + str(root / (boot + ".qmp")) + ",server=on,wait=off",
            "-no-reboot", "-serial", "stdio", "-device", "qemu-xhci",
            "-drive", "if=none,id=live,format=raw,file=" + str(root / "usb.img"),
            "-device", "usb-storage,drive=live,bootindex=1",
            "-netdev", "user,id=n,restrict=on,hostfwd=tcp:127.0.0.1:19445-:3333,hostfwd=tcp:127.0.0.1:19446-:80,hostfwd=tcp:127.0.0.1:19447-:22",
            "-device", "virtio-net-pci,netdev=n,romfile="]
    if os.getenv("QEMU_DATA"):
        args += ["-L", os.environ["QEMU_DATA"]]
    if boot == "UEFI":
        ovmf = Path(os.getenv("OVMF", "/usr/share/OVMF"))
        var = shutil.copyfile(ovmf / "OVMF_VARS_4M.fd", root / "vars")
        args += ["-drive", "if=pflash,format=raw,readonly=on,file=" + str(ovmf / "OVMF_CODE_4M.fd"),
                 "-drive", "if=pflash,format=raw,file=" + str(var)]
    with log.open("wb") as serial:
        vm = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=serial)
    try:
        for _ in range(120):
            require(vm.poll() is None, "QEMU stopped")
            output = log.read_bytes() if log.exists() else b""
            if b"Panel http://" in output and b"lease of" in output:
                break
            time.sleep(1)
        require(b"Panel http://" in output and b"lease of" in output, "DHCP / HTTP")

        for _ in range(100):
            view = log.read_bytes()
            screen = view[view.rfind(b"N100 SATA Recovery"):]
            if b"SSH root@10.0.2.15:22 SHA256:" in screen and b"USB drive at startup" in screen:
                break
            time.sleep(0.2)
        require(not any(word.encode() in view for word in FORBIDDEN), "unexpected local menu")
        require(screen.isascii() and all(word.encode() in screen for word in READY), "English screen with both URLs")
        check_ssh_password(root, boot, password, view)
        offset = log.stat().st_size
        vm.stdin.write(b"1\n2\n3\n4\n5\n6\n7\n0\n\n")
        vm.stdin.flush()
        time.sleep(2.5)
        extra = log.read_bytes()[offset:]
        require(vm.poll() is None and not any(word.encode() in extra for word in
                FORBIDDEN + ("Working.", "to return", "CONFIRM-", "4096 bytes")), "console accepted input")
        check_monitor(root, boot)
        print(boot, "Read-only screen OK: both URLs, SSH, no local menu, digits ignored")
        for host in ("10.0.2.15", "nas-recovery.local"):
            legacy = http.client.HTTPConnection("127.0.0.1", 19446, timeout=10)
            legacy.request("GET", "/", headers={"Host": host})
            redirected = legacy.getresponse()
            require(redirected.status == 302 and redirected.getheader("Location") == "http://" + host + ":3333/", "port 80")
            redirected.read()
            legacy.close()

        cookie = nonce = ""

        def request(op, data=b"", expected=200, origin="http://nas-recovery.local:3333", replay=None, host="nas-recovery.local:3333"):
            nonlocal cookie, nonce
            client = http.client.HTTPConnection("127.0.0.1", 19445, timeout=600)
            headers = {"Host": host, "X-Live": "1", "Cookie": cookie,
                       "X-Once": nonce if replay is None else replay, "Origin": origin}
            if op == "overview":
                headers["X-Lang"] = "both"
            client.request("GET" if op in ("", "status", "progress", "overview") else "POST", "/" + op, data, headers)
            response = client.getresponse()
            body = response.read()
            require(response.status == expected, op + " HTTP " + str(response.status))
            nonce = response.getheader("X-Once", nonce)
            cookie = response.getheader("Set-Cookie", cookie).split(";")[0]
            client.close()
            return body

        require(b"0.6.0-beta.8" in request("status"), "Live")
        require(b"0.6.0-beta.8" in request("status", host="10.0.2.15:3333"), "IPv4")
        require(b'id="signin"' in request("", host="10.0.2.15:3333"), "IPv4 login form")
        request("status", expected=403, host="10.0.2.15:4333")
        request("progress", expected=204)
        request("fix", expected=403)
        request("menu-check", expected=403)
        request("menu-enable", expected=403)
        request("menu-restore", expected=403)
        request("menu-disable", expected=403)
        request("overview", expected=403)
        request("resume", expected=403)
        request("access", expected=403)
        request("setup", expected=403)
        login = json.dumps(dict(user="root", password=password)).encode()
        request("login", login, 403, "http://invalid.example")
        request("login", login, 403, "http://nas-recovery.local:3333", host="10.0.2.15:3333")
        request("login", login, origin="http://10.0.2.15:3333", host="10.0.2.15:3333")
        request("logout", origin="http://10.0.2.15:3333", host="10.0.2.15:3333")
        print(boot, "Вход по IPv4 на порту 3333, выход и отказ при подмене адреса OK")
        if old:
            cookie = old
            request("resume", expected=403)
        if boot == "UEFI":
            from playwright.sync_api import sync_playwright
            with sync_playwright() as api:
                browser = api.chromium.launch(executable_path=shutil.which("google-chrome") or shutil.which("chromium"), args=[
                    "--no-proxy-server","--host-resolver-rules=MAP nas-recovery.local 127.0.0.1:19445, MAP * ~NOTFOUND","--disable-background-networking"])
                page = browser.new_page(viewport={"width":390,"height":844})
                page.emulate_media(color_scheme="light")
                page.goto("http://nas-recovery.local:3333/")
                page.locator("#info").filter(has_text="N100 SATA").wait_for(state="attached")
                page.wait_for_selector("#password")
                require(page.input_value("#user") == "root", "prefilled user")
                require(page.evaluate("document.activeElement.id") == "password", "password focus")
                require(page.input_value("#lang") == "en" and page.inner_text("#login") == "Sign in", "English by default")
                require("recovery" not in page.inner_text("header"), "password shown before login")
                page.click("#theme")
                require(page.get_attribute("html", "data-theme") == "dark", "dark login")
                require(page.evaluate("document.documentElement.scrollWidth <= innerWidth"), "mobile layout")
                page.select_option("#lang", "ru")
                page.reload()
                page.wait_for_selector("#password")
                require(page.input_value("#lang") == "ru" and page.inner_text("#login") == "Войти", "saved Russian")
                require(page.get_attribute("html", "data-theme") == "dark", "dark login remembered")
                print("Default English, dark theme and Russian selection retained after reload OK")
                page.fill("#password","incorrect")
                page.click("#login")
                page.locator("#out").filter(has_text="отклонён").wait_for()
                require(page.locator("#tools").is_hidden(), "invalid login")
                time.sleep(2)
                page.fill("#password",password)
                page.press("#password", "Enter")
                page.wait_for_selector("#fix",timeout=90000)
                page.wait_for_selector("#ssh-login")
                require(page.locator("#ssh, #pub").count() == 0, "SSH key controls removed")
                require(all(part in page.inner_text("header") for part in ("SSH", "22", "root", "recovery")), "Russian SSH hint")
                require(page.inner_text("#off").strip() == "Выключить устройство", "Russian shutdown button")
                require(page.locator("footer details [data-op='test']").count() == 1, "test tools in footer")
                require(page.is_visible("#copies") and page.locator("#copies select").count() == 0, "backup list")
                require(all(page.is_visible("#" + op) for op in ("fix", "backup", "restore")), "visible actions")
                require(page.inner_text("#fix").strip() == "Исправить SATA" and
                        page.inner_text("#backup").strip() == "Сохранить текущий BIOS" and
                        page.inner_text("#restore").strip() == "Откатить SATA", "Russian actions")
                require("второй порт sata" in page.text_content("#rollback-note").lower(), "Russian rollback notice")
                page.select_option("#lang", "en")
                require(all(part in page.inner_text("header") for part in ("SSH", "22", "root", "recovery")), "English SSH hint")
                require(page.inner_text("#off").strip() == "Shut down device", "English shutdown button")
                require(page.inner_text("#fix").strip() == "Repair SATA" and
                        page.inner_text("#backup").strip() == "Save current BIOS" and
                        page.inner_text("#restore").strip() == "Roll back SATA", "English actions")
                require("second sata port" in page.text_content("#rollback-note").lower(), "English rollback notice")
                page.reload()
                page.wait_for_selector("#fix")
                if not page.locator("#diagnostics").evaluate("el => el.open"):
                    page.click("#diagnostics > summary")
                page.locator("#info").filter(has_text="N100 SATA").wait_for()
                require(page.input_value("#lang") == "en" and page.inner_text("#fix").strip() == "Repair SATA", "saved language")
                require(not any("А" <= c <= "я" for selector in ("#info", "#tools", "#out", "#footer") for c in page.text_content(selector)), "English panel")
                for op in ("backup", "restore", "fix"):
                    with page.expect_response(lambda r: r.url.endswith("/" + op) and r.request.method == "POST"):
                        page.click("#" + op)
                    page.locator("#out").filter(has_text="STOP").wait_for()
                    require(page.locator("#decision").is_hidden(), "unexpected confirmation on unsupported CPU")
                page.select_option("#lang", "ru")
                require("Исправить SATA" in page.inner_text("#fix") and "СТОП" in page.inner_text("#out"), "Russian result")
                page.click("#logout")
                page.wait_for_selector("#login")
                require("recovery" not in page.inner_text("header"), "password shown after logout")
                page.reload()
                page.wait_for_selector("#login")
                require(page.locator("#tools").is_hidden(),"logout")
                check_actions(browser, request("").decode())
                browser.close()
                print("Chromium 390px · RU/EN persisted, anonymous diagnostics, wrong password rejected, prefilled root, login on Enter, reload, BIOS save / SATA rollback / repair refusals, logout and reload OK")
        request("login", json.dumps(dict(user="guest", password=password)).encode(), 403)
        request("login", login, 429)
        time.sleep(2)
        request("login", json.dumps(dict(user="root", password=secrets.token_hex(16))).encode(), 403)
        time.sleep(3)
        request("login", login)
        require(cookie.startswith("nsr-live=") and nonce, "session")
        previous = cookie
        request("resume", replay="")
        request("logout", expected=403, origin="http://invalid.example")
        request("logout")
        cookie = previous
        request("resume", expected=403)
        request("login", login)
        require(cookie != previous, "session rotation")
        request("resume", replay="")
        require(request("ssh").decode().strip() == "Команда отклонена", "SSH key endpoint disabled")
        print(boot, "SSH key upload refused")
        info = request("bios").decode()
        require("RTC NVMEM" in info and "запрещены" in info and "rtc_cmos PNP0B00 · размер" in info,"RTC")
        print(info.strip())
        used = nonce
        require(b"256/256" in request("model"), "CMOS")
        request("test", expected=403, replay=used)
        for op in ("fix", "backup", "restore"):
            require(b"STOP" in request(op), op)
        require(b"4096" in request("cycle", bytes(4096)), "invalid A")
        request("progress", expected=204)
        if not old:
            require(b"SHA-256 OK" in request("test"), "USB")
            if descriptor:
                for op in ("cycle", "cycle-a"):
                    result = request(op, descriptor)
                    require(result.count(b"PASS 16 MiB") == result.count(b"tail unchanged") == 2, op)
        else:
            require("контрольный файл проверен".encode() in request("status"), "persistence")
        saved = None
        if descriptor:
            file = request("download-simulation")
            require(len(file) == 16777321 and file[8] == 7 and
                    hashlib.sha256(file[:-64]).hexdigest().encode() == file[-64:], "NSR")
            saved = hashlib.sha256(file).digest()
        overview = json.loads(request("overview"))
        require(overview["free"]>0 and overview["menu"]=="idle","no automatic SPI probe")
        require("Запись не выполнялась" in request("menu-check").decode(),"read-only check")
        require(json.loads(request("overview"))["menu"] in ("cpu","pci"),"reject unsupported guest")
        require("не изменены" in request("menu-enable", b"CMOS enable fake").decode(), "no RTC changes")
        require("не изменены" in request("menu-disable", b"CMOS manual fake").decode(), "no unverified disable")
        if boot == "BIOS":
            require(not overview["setup"],"legacy setup")
        request("reboot" if boot == "UEFI" else "poweroff")
        require(vm.wait(timeout=30) == 0, "shutdown")
        print(boot, "OK · DHCP, HTTP 3333, headless root login, resume, logout, stale cookie refusal, CSRF, replay, CMOS model, profile refusals, USB,", "restart" if boot == "UEFI" else "shutdown")
        return saved, cookie
    finally:
        if vm.poll() is None:
            vm.kill()
            vm.wait()


def read_fat_backup(img):
    # Read the second partition independently after a clean guest shutdown.
    drive = str(img) + "@@" + str(257 << 20)
    data = subprocess.check_output(["mtype", "-i", drive, "::/check-000001.nsr"])
    require(len(data) == 16777321 and data[:9] == b"NSR10001" + bytes([7]), "FAT32 NSR header")
    require(hashlib.sha256(data[:-64]).hexdigest().encode() == data[-64:], "FAT32 NSR digest")
    return hashlib.sha256(data).digest()


if __name__ == "__main__":
    img = Path(sys.argv[1])
    require(img.is_file() and img.suffix == ".img", "IMG")
    expected = Path(str(img) + ".sha256").read_text().split()[0]
    with img.open("rb") as f:
        check = hashlib.sha256()
        while chunk := f.read(1 << 20):
            check.update(chunk)
        require(check.hexdigest() == expected, "SHA-256")
        require(f.tell() == 769 << 20, "IMG size")
        f.seek(0)
        head = f.read(4608)
        require(head[510:512] == bytes((85, 170)) and head[4096:4099] == b"NSR", "MBR")
        require(head[446] == 128 and head[478:510] == bytes(32), "two partitions")
        require(struct.unpack_from("<B3xII", head, 450) == (12, 2048, 524288), "boot")
        require(struct.unpack_from("<B3xII", head, 466) == (12, 526336, 1048576), "store")
        for start, label in ((1, b"N100-SATA"), (257, b"NSR-STORE")):
            f.seek((start << 20) + 71)
            require(f.read(11).rstrip() == label and f.read(8) == b"FAT32   ", "FAT32 " + label.decode())
    print("SHA-256", expected, img.name)
    print("IMG OK · FAT32 256 MiB + FAT32 512 MiB")
    fixture = Path(sys.argv[2]).read_bytes() if len(sys.argv) > 2 else None
    if fixture is not None:
        require(hashlib.sha256(fixture).hexdigest() ==
                "1c893a3108aae0d358ff3cd54335dd2fad3e1938d8102ab83ffa8663753ce6b4", "A")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        shutil.copyfile(img, root / "usb.img")
        before, old = scenario(root, "UEFI", fixture, None)
        if os.getenv("NSR_FAT_PROBE"):
            checksum = read_fat_backup(root / "usb.img")
        after, _ = scenario(root, "BIOS", fixture, old)
        if os.getenv("NSR_FAT_PROBE"):
            require(checksum == read_fat_backup(root / "usb.img"), "FAT32 backup changed")
            print("FAT32 NSR persistence OK · same SHA-256 after BIOS boot and shutdown")
        require(before == after, "backup changed")
        print("USB persistence OK")
        if fixture:
            print("SPI model B-A-B and A-B-A · 4 x 16 MiB verified · unchanged tail · downloaded NSR SHA-256",after.hex())
        else:
            print("No external descriptor. SPI model omitted.")
