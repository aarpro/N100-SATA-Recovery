"""Offline Intel HWSEQ tests. Only accepts the test executable from build-io.sh."""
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
for a,b in [([0,7,19],[3,12,31]),([3,12,31],[0,7,19])]:
    target=raw[:4096]
    for i,x,y in zip([0x128,0x1fa,0x1fc],a,b):
        raw[i]=x
        target[i]=y
    run("ok",0,b"erase=1 program=64")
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
