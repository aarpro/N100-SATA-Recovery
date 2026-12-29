"""Проверка букв на снимке виртуального монитора, независимо от ttyS0."""
import gzip
import json
import os
from pathlib import Path
import socket
import struct
import time


READY = ("N100 SATA Recovery 0.6.0-beta.7", "Open the web panel in a browser on the same network:",
         "http://10.0.2.15:3333", "http://nas-recovery.local:3333", "SSH root@10.0.2.15:22 SHA256:")
FORBIDDEN = ("Local menu", "Choice", "Enter a number", "Technical diagnostics", "Save current BIOS",
             "Repair SATA", "Roll back SATA", "Check BIOS menu access", "Test saving to USB",
             "Simulate CMOS", "Shut down NAS", "Shut down device")


def glyphs():
    font = Path(os.getenv("FONTS", "/usr/share/consolefonts")) / "CyrSlav-Fixed16.psf.gz"
    data = gzip.decompress(font.read_bytes())
    if data[:4] != bytes((0x36, 4, 2, 16)):
        raise ValueError("Expected CyrSlav-Fixed16 PSF1 with Unicode map")
    table = {}
    index = 0
    for (code,) in struct.iter_unpack("<H", data[4100:]):
        if code == 0xffff:
            index += 1
        else:
            table[chr(code)] = data[4+16*index:20+16*index]
    return table


def displayed(ppm, table):
    # VGA может добавлять девятый столбец. Сверяем восемь точек каждой строки.
    magic, dims, maxval, rgb = ppm.split(b"\n", 3)
    w, h = map(int, dims.split())
    if (magic, maxval, len(rgb)) != (b"P6", b"255", w*h*3):
        raise ValueError("PPM")
    plane = rgb[1::3].translate(bytes(int(i > 70) for i in range(256)))
    symbols = {data: char for char, data in table.items() if char in "".join(READY + FORBIDDEN)}
    for width in (8, 9):
        for y in range(0, min(h - 15, 400), 16):
            row = []
            for x in range(0, min(w - 7, 80 * width), width):
                cell = bytes(sum(pixel << (7-i) for i, pixel in enumerate(plane[k:k+8]))
                             for k in range(y*w+x, (y+16)*w+x, w))
                row.append(symbols.get(cell, " "))
            yield "".join(row)


def check_monitor(root, boot):
    table = glyphs()
    path = root / (boot + ".ppm")
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(8)
        sock.connect(str(root / (boot + ".qmp")))
        with sock.makefile("rb") as stream:
            def command(name, **args):
                sock.sendall(json.dumps({"execute": name, "arguments": args}).encode() + b"\n")
                while True:
                    message = json.loads(stream.readline())
                    if "error" in message:
                        raise RuntimeError(message["error"])
                    if "return" in message:
                        return
            if "QMP" not in json.loads(stream.readline()):
                raise RuntimeError("QMP")
            command("qmp_capabilities")
            for _ in range(12):
                command("screendump", filename=str(path))
                raw = path.read_bytes()
                text = "\n".join(displayed(raw, table))
                if all(word in text for word in READY) and not any(word in text for word in FORBIDDEN):
                    print(boot, "VGA OK", raw.splitlines()[1].decode(), "panel URLs, SSH and no local menu")
                    return
                time.sleep(0.5)
            raise RuntimeError(boot + " VGA: неверные адреса панели, строка SSH или показано локальное меню")
