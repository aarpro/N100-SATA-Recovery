// SPDX-License-Identifier: GPL-2.0-only
// Test-only replacement for mapbar. There is no PCI path in this executable.
#include <assert.h>
static uint32_t regs[1024];
static uint8_t nor[FULL];
static unsigned erases, programs;
static unsigned rdid_count, sfdp_headers;
static const char *fault;
static bool scenario(const char *s) { return !strcmp(fault,s); }
static void mock_sfdp(unsigned addr, uint8_t *data, unsigned len) {
    // Synthetic JEDEC 1.0 (9 DWORDs at 0x30, like GD25LQ128D) and 1.6.
    bool old = scenario("gd") || scenario("gd-read");
    uint8_t t[256] = {
        'S','F','D','P',old?0:6,1,1,0xff,
        0,old?0:6,1,old?9:16,0x30,0,0,0xff,
        0xc8,0,1,3,0x80,0,0,0xff,
        [0x30]=0xe5,0x20,0xf1,0xff,0xff,0xff,0xff,0x07,
        [0x4c]=12,0x20,15,0x52,16,0xd8,0,0,
        [0x58]=0x80,
    };
    if (!addr) ++sfdp_headers;
    if (scenario("no-sfdp")) memset(t,0xff,sizeof t);
    if (scenario("short")) t[11]=8;
    if (scenario("many")) t[6]=0xff;
    if (scenario("overlap")) t[12]=16;
    if (scenario("pointer")) t[14]=0xff;
    if (scenario("map")) t[16]=0x81;
    if (scenario("density")) t[0x37]=3;
    if (scenario("four-byte")) t[0x32]|=4;
    if (scenario("one-byte")) t[0x30]&=~4;
    if (scenario("small-page")) t[0x58]=0x50;
    if (scenario("wsr")) t[0x30]|=8;
    if (scenario("erase-size")) t[0x30]|=2;
    if (scenario("opcode")) t[0x31]=0xd8;
    if (scenario("erase-type")) t[0x4c]=0;
    if (scenario("conflict")) t[0x4f]=0x20;
    if (scenario("unstable") && sfdp_headers==2) t[4]^=1;
    if (scenario("late-change") && sfdp_headers>2) t[0x37]=3;
    if (scenario("sfdp-error")) regs[1]|=2;
    assert(addr+len<=sizeof t && (addr&63)+len<=64);
    memcpy(data,t+addr,len);
}
static void check_end(void) {
    fprintf(stderr,"erase=%u program=%u\n",erases,programs);
    uint8_t bc;
    assert(control_read(&bc));
    assert(bc==(!strcmp(fault,"locked")?0x8a:!strcmp(fault,"smm")?0xa8:
                !strcmp(fault,"on")?0x89:0x88));
    fprintf(stderr,"BCR restored=%02x\n",bc);
    assert(!memcmp(nor+SECTOR,expected+SECTOR,FULL-SECTOR));
    if (scenario("ok") || scenario("gd") || scenario("unknown") || scenario("manual"))
        assert(erases==1 && programs && !memcmp(nor,target,SECTOR));
}
static volatile uint8_t *mapbar(const char *bdf,bool sata,bool writing,bool status) {
    assert(!sata && !status);
    if(fault)return (uint8_t*)regs;
    fault=bdf;
    control_fd=memfd_create("control",MFD_CLOEXEC);
    uint8_t bc=!strcmp(fault,"locked")?0x8a:!strcmp(fault,"smm")?0xa8:
               !strcmp(fault,"on")?0x89:0x88;
    assert(control_fd>=0 && pwrite(control_fd,&bc,1,0xdc)==1);
    if (!strcmp(fault,"denied")) {
        char path[64];
        snprintf(path,sizeof path,"/proc/self/fd/%d",control_fd);
        int ro=open(path,O_RDONLY);
        assert(ro>=0);
        close(control_fd);
        control_fd=ro;
    }
    // Inject the same reference bytes for the read-only and ID test commands.
    if (!writing) {
        FILE *f=fopen("mock.bin","rb");
        assert(f && fread(expected,1,FULL,f)==FULL);
        fclose(f);
    }
    memcpy(nor,expected,FULL);
    regs[1]=0xe000;
    regs[0xc4/4]=scenario("manual")?0x2005:scenario("bad-vscc")?0xd805:0x80000000;
    regs[0x50/4]=!strcmp(fault,"frap")?7:0x707;
    memcpy(regs+0x54/4,nor+0x40,48);
    if (!strcmp(fault,"protected"))regs[0x84/4]=0x80000000;
    if (!strcmp(fault,"race"))nor[3900]^=1;
    atexit(check_end);
    return (uint8_t*)regs;
}
void __wrap_mmio_le_writel(uint32_t val,void *p) {
    assert(p==regs+0xb4/4);
    unsigned off[]={16,48,64,128};
    memcpy(regs+0xb8/4,nor+off[val>>12]+(val&0xff),4);
}
void __wrap_mmio_writew(uint16_t val,void *p) {
    if(p==regs+1){regs[1]&=~(val&7);return;}
    assert(p==(uint8_t*)regs+6 && (val&1));
    unsigned addr=regs[2],len=1+((val>>8)&63);
    uint8_t *data=(uint8_t*)(regs+4);
    assert(addr<=FULL-len);
    regs[1]|=1;
    uint8_t bc;
    assert(control_read(&bc));
    if (armed) assert(bc==0x89);
    else assert(bc==(!strcmp(fault,"locked")?0x8a:!strcmp(fault,"smm")?0xa8:
                     !strcmp(fault,"on")?0x89:0x88));
    switch((val>>1)&15) {
    case 0: memcpy(data,nor+addr,len);break;
    case 5: mock_sfdp(addr,data,len);break;
    case 6:
        regs[4]=!strcmp(fault,"id")?0:!strcmp(fault,"blank")?0xffffff:
                (scenario("gd") || scenario("gd-read"))?0x1860c8:
                (scenario("unknown") || scenario("other"))?0x1860ab:
                scenario("other-gd")?0x1840c8:scenario("db-conflict")?0x1740ef:0x1860ef;
        if (scenario("id-change") && rdid_count++) regs[4]^=1;
        if(!strcmp(fault,"rdid-error"))regs[1]|=2;
        break;
    case 8: regs[4]=scenario("busy")?1:scenario("bp")?4:0;break;
    case 3:
        assert(!addr && !erases++);
        if(!strcmp(fault,"erase")){regs[1]|=2;break;}
        memset(nor,0xff,SECTOR);break;
    case 2:
        assert(erases==1 && addr+len<=SECTOR && (addr&63)+len<=64);
        programs++;
        if(!strcmp(fault,"program")){regs[1]|=4;break;}
        for(unsigned i=0;i<len;i++)nor[addr+i]&=data[i];
        break;
    default: abort();
    }
}
