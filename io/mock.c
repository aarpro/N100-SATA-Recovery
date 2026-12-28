// SPDX-License-Identifier: GPL-2.0-only
// Test-only replacement for mapbar. There is no PCI path in this executable.
#include <assert.h>
static uint32_t regs[1024];
static uint8_t nor[FULL];
static unsigned erases, programs;
static const char *fault;
static void check_end(void) {
    fprintf(stderr,"erase=%u program=%u\n",erases,programs);
    uint8_t bc;
    assert(control_read(&bc));
    assert(bc==(!strcmp(fault,"locked")?0x8a:!strcmp(fault,"smm")?0xa8:
                !strcmp(fault,"on")?0x89:0x88));
    fprintf(stderr,"BCR restored=%02x\n",bc);
    assert(!memcmp(nor+SECTOR,expected+SECTOR,FULL-SECTOR));
    if (!strcmp(fault,"ok") || !strcmp(fault,"gd")) assert(erases==1 && programs && !memcmp(nor,target,SECTOR));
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
    case 6:
        regs[4]=!strcmp(fault,"id")?0:!strcmp(fault,"blank")?0xffffff:
                (!strcmp(fault,"gd") || !strcmp(fault,"gd-read"))?0x1860c8:!strcmp(fault,"other")?0x1860ab:
                !strcmp(fault,"wrong-model")?0x1840c8:0x1860ef;
        if(!strcmp(fault,"rdid-error"))regs[1]|=2;
        break;
    case 8: regs[4]=0;break;
    case 3:
        assert(!addr && !erases++);
        if(!strcmp(fault,"erase")){regs[1]|=2;break;}
        memset(nor,0xff,SECTOR);break;
    case 2:
        assert(erases==1 && addr+len<=SECTOR);
        programs++;
        if(!strcmp(fault,"program")){regs[1]|=4;break;}
        for(unsigned i=0;i<len;i++)nor[addr+i]&=data[i];
        break;
    default: abort();
    }
}
