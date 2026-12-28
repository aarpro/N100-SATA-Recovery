"""Offline Intel HWSEQ tests. Only accepts the test executable from build-io.sh."""
import os
import tempfile
import struct
import subprocess
import sys

raw = bytearray([0x55]) * (1 << 24)
struct.pack_into("<4I",raw,16,0xff0a55a,0x40003,0x46100208,0x1401b0)
struct.pack_into("<I",raw,48,0xf5)
struct.pack_into("<16I",raw,64,0,0xfff0600,0x5ff0001,*([0x7fff]*13))
def run(case,rc,counts,op="descriptor-live"):
    p=subprocess.run([sys.argv[1],op,case],input=raw+target,stderr=subprocess.PIPE,timeout=30)
    print(case,p.returncode,p.stderr[-160:])
    assert p.returncode==rc and counts in p.stderr and b"BCR restored=" in p.stderr
def check_reads():
    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "mock.bin"), "wb") as f:
            f.write(raw)
        for case,info in [
            ("on", b"Winbond JEDEC=EF6018 16 MiB profile=supported"),
            ("gd-read", b"GigaDevice JEDEC=C86018 16 MiB profile=supported"),
            ("other", b"SPI JEDEC=AB6018 16 MiB profile=read-only"),
            ("wrong-model", b"GigaDevice JEDEC=C84018 16 MiB profile=read-only"),
            ("rdid-error", None), ("blank", None), ("id", None),
        ]:
            for op in ("identify", "read"):
                p=subprocess.run([os.path.abspath(sys.argv[1]),op,case],cwd=d,
                                 input=b"",capture_output=True,timeout=30)
                assert p.returncode==(0 if info else 19), (case,op,p.returncode,p.stderr[-200:])
                expected=(info if op=="identify" else raw) if info else b""
                assert p.stdout==expected, (case,op,len(p.stdout))
                assert b"erase=0 program=0" in p.stderr and b"BCR restored=" in p.stderr
            print("identify + read",case,info,"PASS")
check_reads()
for a,b in [([0,7,19],[3,12,31]),([3,12,31],[0,7,19])]:
    target=raw[:4096]
    for i,x,y in zip([0x128,0x1fa,0x1fc],a,b):
        raw[i]=x
        target[i]=y
    run("ok",0,b"erase=1 program=64")
    run("gd",0,b"erase=1 program=64")
    for mode in ("other", "wrong-model"):
        run(mode,28,b"erase=0 program=0")
    for mode in ("blank", "rdid-error"):
        run(mode,19,b"erase=0 program=0")
    run("on",0,b"erase=1 program=64","descriptor")
    run("legacy",26,b"erase=0 program=0","descriptor")
    for mode in ("locked","smm","denied"):
        run(mode,26,b"erase=0 program=0")
    for mode,code in [("id",19),("frap",16),("race",22),("protected",16)]:
        run(mode,code,b"erase=0 program=0")
    run("erase",24,b"erase=1 program=0")
    run("program",24,b"erase=1 program=1")
    target[100]^=1
    run("invalid",22,b"erase=0 program=0")
