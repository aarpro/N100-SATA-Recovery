// SPDX-License-Identifier: GPL-2.0-only
// Dedicated child for the Live program. Not a general-purpose flash utility.
#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <fcntl.h>
#include <unistd.h>
#include <errno.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <libflashrom.h>
#include "sfdp.h"

#define FULL (1u<<24)
#define SECTOR 4096u
void *nsr_spi_bar;
// Called by the pinned flashrom HWSEQ probe. A helper serves one request.
// A successful hardware ID read does not require an entry in flashrom's table.
static unsigned jedec;
static bool chip_conflict;
static char part[128];
void nsr_part(const char *vendor, const char *name) {
    if (vendor && name) snprintf(part,sizeof(part),"%s %s",vendor,name);
}
void nsr_rdid(unsigned vendor, unsigned model, int conflict) {
    jedec = (vendor << 16) | model;
    chip_conflict = conflict;
}
int nsr_geometry(unsigned size, unsigned second, unsigned only4k) {
    return !second && size == FULL && only4k && jedec && jedec != 0xffffff;
}
static const char *profile(const struct flashrom_flashctx *chip) {
    uint32_t vscc = ((volatile uint32_t *)nsr_spi_bar)[0xc4/4];
    return check_profile(chip,jedec,vscc,chip_conflict);
}
static bool armed, erased;
static unsigned next;
static uint8_t expected[FULL], live[FULL], target[SECTOR];
int nsr_erase(unsigned addr, unsigned n) {
    if (!armed || erased || addr || n!=SECTOR) return 0;
    erased=true;
    return 1;
}
int nsr_program(unsigned addr, unsigned n) {
    if (!armed || !erased || !n || addr<next || addr>=SECTOR || n>SECTOR-addr) return 0;
    next=addr+n;
    return 1;
}
static bool guard_test(void) {
    if (nsr_erase(0,4096) || nsr_program(0,1)) return false;
    armed=true;
    return !nsr_erase(4096,4096) && !nsr_erase(0,65536) && nsr_erase(0,4096)
      && !nsr_erase(0,4096) && !nsr_program(4096,1) && !nsr_program(1,~0u)
      && nsr_program(0,256) && !nsr_program(0,256) && nsr_program(4095,1);
}
static bool valid_transition(void) {
    const unsigned pos[]={0x128,0x1fa,0x1fc};
    const unsigned a[]={3,12,31},b[]={0,7,19};
    bool reverse=expected[pos[0]]==0;
    for (int i=0;i<3;i++) {
        if (expected[pos[i]]!=(reverse?b:a)[i]) return false;
        live[pos[i]]=(reverse?a:b)[i];
    }
    return !memcmp(live,target,SECTOR);
}
// Keep the verified SPI function open. Live may request BIOSWE only on
// an unlocked controller and only for the already confirmed sector write.
static int control_fd = -1;
static bool restore_we;
static bool control_read(uint8_t *value) {
    return control_fd >= 0 && pread(control_fd,value,1,0xdc)==1 && *value!=0xff;
}
static bool finish_write(void) {
    if (!restore_we) return true;
    uint8_t bc,check;
    if (!control_read(&bc)) return false;
    bc &= (uint8_t)~1u;
    if (pwrite(control_fd,&bc,1,0xdc)!=1 || !control_read(&check) || check!=bc)
        return false;
    restore_we=false;
    return true;
}
static void cleanup_control(void) {
    if (!finish_write()) fprintf(stderr,"BIOSWE restore failed\n");
}
static bool begin_write(bool request) {
    uint8_t bc,check;
    if (!control_read(&bc) || (bc & 0x22)) return false;
    if (bc & 1) return true;
    if (!request || atexit(cleanup_control)!=0) return false;
    // The normal write-enable step from flashrom 1.4.0, without changing
    // BLE, SMM_BWP, protected ranges or other controller policy.
    bc |= 1;
    if (pwrite(control_fd,&bc,1,0xdc)!=1) return false;
    restore_we=true;
    return control_read(&check) && check==bc;
}
static volatile uint8_t *mapbar(const char *bdf, bool sata, bool writing, bool status) {
    // Refuse accidental direct hardware use of the internal pipe protocol.
    // This is an interlock, not a security boundary against a privileged user.
    if (writing) {
        // Independent, fail-closed check before any writable hardware mapping.
        FILE *cpu = fopen("/proc/cpuinfo", "r");
        if (!cpu) return NULL;
        char line[1024];
        bool n100 = false;
        while (fgets(line, sizeof line, cpu)) {
            if (strncmp(line, "model name", 10)) continue;
            if (strstr(line, "Intel") && !strstr(line, "N150")) {
                for (char *p = strtok(line, " \t\r\n"); p; p = strtok(NULL, " \t\r\n"))
                    if (!strcmp(p, "N100")) n100 = true;
            }
            break;
        }
        fclose(cpu);
        if (!n100) return NULL;
        char exe[4096], proc[64];
        snprintf(proc,sizeof proc,"/proc/%ld/exe",(long)getppid());
        ssize_t size=readlink(proc,exe,sizeof(exe)-1);
        if(size<0)return NULL;
        exe[size]=0;
        char *base=strrchr(exe,'/');
        if(!base || strcmp(base,"/n100-live"))return NULL;
    }
    if (strlen(bdf)!=12 || strspn(bdf,"0123456789abcdef:.")!=12) return NULL;
    char path[80];
    snprintf(path,sizeof path,"/sys/bus/pci/devices/%s",bdf);
    int dir=open(path,O_RDONLY|O_DIRECTORY);
    if (dir<0) return NULL;
    int cfg=openat(dir,"config",writing?O_RDWR:O_RDONLY);
    uint32_t id=0;
    if (cfg<0 || pread(cfg,&id,4,0)!=4 || id!=(sata?0x54d38086:0x54a48086)) return NULL;
    unsigned offset=0;
    if (sata) {
        uint16_t command;
        uint32_t abar;
        if (pread(cfg,&command,2,4)!=2 || !(command&2) ||
            pread(cfg,&abar,4,0x24)!=4 || (abar&1) || !(abar&~15u)) {
            fprintf(stderr,"AHCI BAR5 memory decoding unavailable\n");return NULL;
        }
        // sysfs maps at the page boundary, including for a 2 KiB ABAR.
        offset=abar & 0xff0;
        if(offset>4096-16) return NULL;
    } else {
        struct stat st;
        if (fstatat(dir,"driver",&st,AT_SYMLINK_NOFOLLOW)==0 || errno!=ENOENT) {fprintf(stderr,"SPI driver bound or driver status unknown\n");return NULL;}
        uint8_t bc;
        if (pread(cfg,&bc,1,0xdc)!=1 || bc==255) return NULL;
        if(status) printf("BCR=%02x control_ok=%d enable_on_write=%d ",
                          bc,(bc & 0x23)==1,(bc & 0x23)==0);
        if (writing) {
            if (bc & 0x22) {fprintf(stderr,"BIOS control prevents write\n");return NULL;}
            if (control_fd>=0) close(control_fd);
            control_fd=cfg;
        }
    }
    int fd=openat(dir,sata?"resource5":"resource0",(sata||status)?O_RDONLY:O_RDWR);
    if (fd<0) {perror("PCI resource");return NULL;}
    void *bar=mmap(NULL,4096,(sata||status)?PROT_READ:PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);
    if(bar==MAP_FAILED)perror("PCI mmap");
    return bar==MAP_FAILED ? NULL:(volatile uint8_t*)bar+offset;
}
static bool permissions(volatile uint8_t *bar,bool writing) {
    uint16_t hs=*(volatile uint16_t *)(bar+4);
    uint32_t frap=*(volatile uint32_t *)(bar+0x50);
    if (hs==0xffff || (hs&0x6020)!=0x6000 || frap==0xffffffff ||
        (frap&7)!=7 || (writing && !(frap&0x100))) return false;
    if (*(volatile uint32_t *)(bar+0x54)!=0) return false;
    for (int i=0;i<6;i++){
        uint32_t pr=*(volatile uint32_t *)(bar+0x84+4*i);
        if (pr&0x8000) return false;
        if (writing && (pr&0x80000000) && !(pr&0x7fff)) return false;
    }
    return true;
}
static bool descriptor_only(struct flashrom_flashctx *chip, struct flashrom_layout **layout) {
    if(flashrom_layout_new(layout)||flashrom_layout_add_region(*layout,0,4095,"descriptor")||
       flashrom_layout_include_region(*layout,"descriptor"))return false;
    flashrom_layout_set(chip,*layout);
    return true;
}
int main(int argc,char **argv) {
    if(argc==2 && !strcmp(argv[1],"selftest"))return guard_test()?0:1;
    if(argc==3 && !strcmp(argv[1],"pi")){
        volatile uint8_t *bar=mapbar(argv[2],true,false,true);
        if(!bar)return 11;
        printf("%u\n",*(volatile uint32_t *)(bar+12));return 0;
    }
    if(argc==3 && !strcmp(argv[1],"status")){
        volatile uint8_t *bar=mapbar(argv[2],false,false,true);
        if(!bar)return 15;
        printf("HSFS=%04x FRAP=%08x read=%d descriptor=%d\n",
          *(volatile uint16_t *)(bar+4),*(volatile uint32_t *)(bar+0x50),
          permissions(bar,false),permissions(bar,true));
        return 0;
    }
    struct stat st;
    if(argc!=3 || fstat(0,&st) || !S_ISFIFO(st.st_mode))return 12;
    const bool dummy=!strcmp(argv[2],"dummy");
    const bool request=!strcmp(argv[1],"descriptor-live");
    const bool writing=request || !strcmp(argv[1],"descriptor");
    const bool identify=!dummy && !strcmp(argv[1],"identify");
    const bool sector=!dummy && !strcmp(argv[1],"read-sector");
    if(!writing && !identify && !sector && strcmp(argv[1],"read"))return 13;
    if (writing && (fread(expected,1,FULL,stdin)!=FULL || fread(target,1,SECTOR,stdin)!=SECTOR)) return 14;
    if(fgetc(stdin)!=EOF || ferror(stdin))return 14;
    struct flashrom_programmer *p=NULL;
    struct flashrom_flashctx *chip=NULL;
    struct flashrom_layout *layout=NULL;
    if(!dummy){
        nsr_spi_bar=(void*)mapbar(argv[2],false,writing,false);
        if(!nsr_spi_bar)return 15;
        if(!permissions(nsr_spi_bar,writing))return 16;
    }
    if(flashrom_init(1))return 17;
    if(flashrom_programmer_init(&p,dummy?"dummy":"internal",
         dummy?"emulate=W25Q128FV,image=dummy.bin":"ich_spi_mode=hwseq")) return 18;
    int rc=19;
    if(flashrom_flash_probe(&chip,p,NULL) || flashrom_flash_getsize(chip)!=FULL)goto end;
    // Neither the flashrom part database nor SFDP is needed to save a backup.
    const char *why = !dummy && (identify || writing) ? profile(chip) : NULL;
    if (identify) {
        const char *vendor=(jedec>>16)==0xef?"Winbond":
                           (jedec>>16)==0xc8?"GigaDevice":"SPI";
        if (part[0]) printf("SPI model: %s\n",part);
        rc=printf("%s JEDEC=%06X 16 MiB check=%s profile=%s",vendor,jedec,
                  why?why:"SFDP",why?"read-only":"supported")>0 && fflush(stdout)==0 ? 0:21;
        goto end;
    }
    // Check again in the process that would actually request BIOSWE.
    if (why) {rc=28;goto end;}
    flashrom_flag_set(chip,FLASHROM_FLAG_VERIFY_AFTER_WRITE,true);
    flashrom_flag_set(chip,FLASHROM_FLAG_VERIFY_WHOLE_CHIP,true);
    flashrom_flag_set(chip,FLASHROM_FLAG_SKIP_UNREADABLE_REGIONS,false);
    flashrom_flag_set(chip,FLASHROM_FLAG_SKIP_UNWRITABLE_REGIONS,false);
    if (sector && !descriptor_only(chip,&layout)) {rc=23;goto end;}
    rc=20;
    if(flashrom_image_read(chip,live,FULL))goto end;
    if(!writing){size_t n=sector?SECTOR:FULL;rc=fwrite(live,1,n,stdout)==n && fflush(stdout)==0 ? 0:21;goto end;}
    rc=22;
    if(memcmp(expected,live,FULL)||!valid_transition())goto end;
    rc=23;
    if(!descriptor_only(chip,&layout))goto end;
    if(!dummy){
        volatile uint8_t *again=mapbar(argv[2],false,true,false);
        if(!again || !permissions(again,true) || !permissions(nsr_spi_bar,true))goto end;
        if (profile(chip)) {rc=28;goto end;}
    }
    rc=26;
    if (!dummy && !begin_write(request)) {
        fprintf(stderr,"BIOSWE not granted; no erase attempted\n");
        goto end;
    }
    armed=true;
    rc=24;
    // libflashrom takes a full comparison buffer, only the selected sector is writable.
    if(!flashrom_image_write(chip,live,FULL,NULL) && (dummy || (erased && next)))rc=0;
    armed=false;
end:
    if (!finish_write()) {
        fprintf(stderr,"BIOSWE restore failed\n");
        rc=27;
    }
    if(chip)flashrom_flash_release(chip);
    if(layout)flashrom_layout_release(layout);
    if(flashrom_programmer_shutdown(p)||flashrom_shutdown())return 25;
    return rc;
}
