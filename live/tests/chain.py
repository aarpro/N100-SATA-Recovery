"""Isolated test binaries. Mock OS and hardware. Optionally use synthetic sector hashes."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

def stub(code, name, body):
    start = code.index("fn " + name + "(")
    brace = code.index("{", start)
    end = code.index("\n}", brace)
    return code[:brace+1] + "\n" + body + code[end:]

synthetic = len(sys.argv) == 1
if synthetic:
    fd = bytearray([0x5c] * 4096)
    fd[0x128], fd[0x1fa], fd[0x1fc] = 3, 12, 31
else:
    fd = Path(sys.argv[1]).read_bytes()
if not synthetic and hashlib.sha256(fd).hexdigest() != "1c893a3108aae0d358ff3cd54335dd2fad3e1938d8102ab83ffa8663753ce6b4":
    sys.exit("A.fd")
with tempfile.TemporaryDirectory() as tmp:
    d = Path(tmp)
    for f in ("Cargo.toml", "Cargo.lock"):
        shutil.copy(f, d)
    for f in ("src", "examples"):
        shutil.copytree(f, d/f)
    if synthetic:
        target = bytearray(fd)
        target[0x128], target[0x1fa], target[0x1fc] = 0, 7, 19
        p = d / "src/lib.rs"
        s = p.read_text()
        for key, data in (("A", fd), ("B", target)):
            prefix = f'pub const {key}: &str = "'
            pos = s.index(prefix) + len(prefix)
            s = s[:pos] + hashlib.sha256(data).hexdigest() + s[pos+64:]
        p.write_text(s)
    p = d/"examples/engine/mod.rs"
    s = p.read_text()
    for name, body in {
        "cpu_name": 'text("cpu")',
        "id": 'Ok([fs::read("identity")?[0];32])',
        "boot": 'Ok(hex(&fs::read("boot")?))',
        "call": (Path("live/tests/io.rs.in")).read_text(),
    }.items():
        s = stub(s, name, body)
    p.write_text(s.replace("/sys/bus/pci/devices", "pci").replace("/sys/block", "block"))
    p = d/"examples/engine/live.rs"
    s = stub(p.read_text(), "store", 'Ok(("usb".into(),boot()?))')
    s = stub(s, "require_ahci", 'Ok(())')
    s = stub(s, "kernel_log", 'text("kernel-log")')
    s = s.replace("/run/nsr-pi.", "nsr-pi.").replace("/sys/bus/pci/devices", "pci")
    p.write_text(s.replace('"/backup"', '"'+str(d/'usb')+'"').replace('"/run"', '"usb"'))
    p = d/"examples/engine/nvmem.rs"
    s = stub(p.read_text(), "supported", "Ok(())")
    s = stub(s, "proof", 'Ok(hex(&fs::read("firmware")?))')
    p.write_text(s.replace('"/run"', '"usb"').replace('"/backup','"usb').replace('"/sys/bus/nvmem/devices"', '"rtc"'))
    env = dict(os.environ, CARGO_TARGET_DIR=str(d/"target"),
               RUSTFLAGS="-Awarnings", CGO_ENABLED="0")
    subprocess.run(["cargo","build","--release","--locked","--example","n100-live"],env=env,cwd=d,check=True)
    shutil.copy(d/"target/release/examples/n100-live", d/"mock")
    for name in ["main.go","net.go","storage.go","screen.go","english.go","overview.go","firmware.go","panel.html"]:
        s = (Path("live")/name).read_text().replace('/bin/n100-live','./mock').replace('/backup','usb')
        if name=="net.go" and synthetic:
            for key, data in (("A", fd), ("B", target)):
                src = Path("src/lib.rs").read_text()
                real = src.split(f'pub const {key}: &str = "')[1][:64]
                assert real in s
                s = s.replace(real, hashlib.sha256(data).hexdigest())
        if name=="storage.go":
            s = s[:s.index("func ready()")]+"func ready() bool {return true}\n"+s[s.index("func persist("):]
        (d/name).write_text(s)
    (d/"A").write_bytes(fd)
    shutil.copy("live/tests/chain.go.in",d/"chain_test.go")
    subprocess.run(["go","test","-v","-timeout=480s","main.go","net.go","storage.go","screen.go","english.go","overview.go","firmware.go","chain_test.go"],
                   cwd=d,env=env,check=True)
    # Build a separate, static probe for QEMU only. Never copy it into the image.
    if synthetic and os.getenv("NSR_FAT_PROBE"):
        with (d/"examples/engine/mod.rs").open("a") as out:
            out.write("\n" + Path("live/tests/fat.rs.in").read_text())
        (d/"examples/n100-live.rs").write_text('#[path = "engine/mod.rs"] mod engine;\nfn main() { engine::fat_probe(); }\n')
        subprocess.run(["cargo", "build", "--release", "--locked", "--example", "n100-live",
                        "--target", "x86_64-unknown-linux-musl"], env=env, cwd=d, check=True)
        shutil.copy(d/"target/x86_64-unknown-linux-musl/release/examples/n100-live", os.environ["NSR_FAT_PROBE"])
