// SPDX-License-Identifier: GPL-2.0-only
// Intel HWSEQ on 8086:54a4. No programming, erase or status write cycles here.
// Return NULL for a compatible part, otherwise a diagnostic for backup-only mode.
#ifndef NSR_SFDP_H
#define NSR_SFDP_H
#include <stdint.h>
#include <stdbool.h>
#include <string.h>

struct flashrom_flashctx;
int nsr_hw_read(const struct flashrom_flashctx *, unsigned cycle, unsigned addr,
                uint8_t *out, unsigned len);

enum { SFDP_READ = 5, READ_ID = 6, READ_SR1 = 8, MAX_HEADERS = 16 };

// Read twice, including parameter pointers. Never trust stale data after a
// failed transaction. Avoid crossing a 64-byte controller buffer boundary.
static bool stable_sfdp(const struct flashrom_flashctx *chip, unsigned addr,
                        uint8_t *out, unsigned len) {
    uint8_t again[64];
    while (len) {
        unsigned n = 64 - (addr & 63);
        if (n > len) n = len;
        if (nsr_hw_read(chip, SFDP_READ, addr, out, n) ||
            nsr_hw_read(chip, SFDP_READ, addr, again, n) ||
            memcmp(out, again, n)) return false;
        addr += n;
        out += n;
        len -= n;
    }
    return true;
}

static uint32_t le32_at(const uint8_t *p) {
    return p[0] | (uint32_t)p[1]<<8 | (uint32_t)p[2]<<16 | (uint32_t)p[3]<<24;
}

// JESD216 Basic Flash Parameter Table (BFPT), DWORDs 1, 2, 8, 9 and 11.
// The 9-DWORD original format guarantees at least 64 bytes via DW1 bit 2.
// Newer tables also specify the page size. All programming bursts are split
// at 64-byte boundaries, even if a part has larger pages.
static const char *check_basic(const uint8_t *b, unsigned words) {
    if (le32_at(b+4) != 0x07ffffffu) return "density";
    if (b[2] & 4) return "addressing"; // 3-byte addressing must be possible.
    if (!(b[0] & 4) || (words >= 11 && (b[40] >> 4) < 6)) return "page";
    if (b[0] & 8) return "status-write"; // No automatic status clearing.
    if ((b[0] & 3) != 1 || b[1] != 0x20) return "erase";
    bool sector = false;
    for (unsigned i = 28; i < 36; i += 2) {
        if (!b[i]) continue;
        if (b[i] == 12 && b[i+1] == 0x20) sector = true;
        else if (b[i+1] == 0x20 || b[i] == 12) return "erase-conflict";
    }
    return sector ? NULL : "erase-type";
}

static const char *check_sfdp(const struct flashrom_flashctx *chip) {
    uint8_t h[8], headers[8 * MAX_HEADERS], b[44];
    if (!stable_sfdp(chip, 0, h, sizeof h)) return "sfdp-read";
    if (memcmp(h,"SFDP",4) || h[5] != 1 || h[7] != 0xff || h[6] >= MAX_HEADERS)
        return "sfdp-header";
    unsigned bytes = (h[6]+1u)*8;
    if (!stable_sfdp(chip,8,headers,bytes)) return "sfdp-read";
    for (unsigned i = 0; i < bytes; i += 8) {
        const uint8_t *p = headers+i;
        unsigned id = p[0] | (unsigned)p[7]<<8;
        if (id == 0xff81) return "sector-map"; // Non-uniform maps not implemented.
        if (id != 0xff00) {
            if (!i) return "sfdp-table";
            continue;
        }
        unsigned words = p[3];
        unsigned addr = le32_at(p+4) & 0x00ffffffu;
        // Bound all reads to the first 4 KiB of SFDP space, outside headers.
        if (p[2] != 1 || p[1] > h[4] || (words != 9 && words < 16) ||
            (words == 9 && p[1] != 0) || (addr & 3) || addr < 8+bytes ||
            addr + words*4 > 4096) return "sfdp-table";
        if (!stable_sfdp(chip,addr,b,words == 9 ? 36 : sizeof b)) return "sfdp-read";
        const char *why = check_basic(b,words);
        if (why) return why;
    }
    return NULL;
}

static const char *check_profile(const struct flashrom_flashctx *chip, unsigned jedec,
                                 uint32_t vscc, bool conflict) {
    uint8_t id[3], sr;
    unsigned mfr = jedec >> 16;
    if (!mfr || mfr == 0xff || mfr == 0x7f || !(jedec & 0xffff) ||
        (jedec & 0xffff) == 0xffff || nsr_hw_read(chip,READ_ID,1,id,3) ||
        id[0] != mfr || id[1] != ((jedec >> 8) & 255) || id[2] != (jedec & 255))
        return "jedec";
    if (conflict) return "chip-conflict";
    const char *why = check_sfdp(chip);
    if (why) return why;
    // VSCC0.CPPTV: controller uses SFDP. Otherwise require matching
    // programmed erase opcode, 4 KiB size and 64-byte writes, WSR clear.
    if (vscc == UINT32_MAX || (!(vscc & 0x80000000u) && (vscc & 0xff0f) != 0x2005))
        return "controller";
    if (nsr_hw_read(chip,READ_SR1,1,&sr,1) || (sr & 0x1f)) return "status";
    return NULL;
}
#endif
