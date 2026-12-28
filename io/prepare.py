"""Build-time restrictions for the pinned upstream flashrom 1.4.0 tree (GPL-2.0)."""
from pathlib import Path

def edit(s, old, new):
    assert s.count(old) == 1, old
    return s.replace(old, new)

# No automatic board enables, PCI writes, Super I/O probing or alternate programmers.
p = Path("internal.c")
s = p.read_text()
p.write_text(s[:s.index("static int get_params")] + """
extern void *nsr_spi_bar;
static int internal_init(const struct programmer_cfg *cfg)
{
    if (!nsr_spi_bar) return 1;
    return ich_init_spi(cfg, nsr_spi_bar, CHIPSET_600_SERIES_ALDER_POINT);
}
""" + s[s.index("const struct programmer_entry programmer_internal"):])

p = Path("flashrom.c")
s = p.read_text()
i = s.index("int ret = 1;",s.index("int prepare_flash_access("))
j = s.index("flash->address_high_byte", i)
assert "bp_func(flash)" in s[i:j]
s = s[:i] + "int ret = 0; /* NSR: never change chip protection, even temporarily. */\n\t" + s[j:]
p.write_text(s)

p = Path("ichspi.c")
s = p.read_text()
s = edit(s, "(HSFS_FDONE | HSFS_FCERR)) == 0", "(HSFS_FDONE | HSFS_FCERR | HSFS_AEL)) == 0")
s = edit(s, "if (hsfs & HSFS_FCERR) {","if (hsfs & (HSFS_FCERR | HSFS_AEL)) {")
s = edit(s, "ich_init_opcodes(ich_gen);\n\n\tif (desc_valid)", """/* Only the dedicated hardware sequencer. */
    if (ich_gen != CHIPSET_600_SERIES_ALDER_POINT || ich_spi_mode != ich_hwseq ||
        !desc_valid || !(tmp2 & HSFS_FDOPSS) || (tmp2 & HSFS_SCIP))
        return ERROR_FLASHROM_FATAL;

    if (desc_valid)""")
s = edit(s, "if (!ichspi_lock)\n\t\t\tich9_set_pr(reg_pr0, i, 0, 0);",
         "/* NSR: never modify protected ranges. */")
s = edit(s,"mmio_writeb(SSFS_FCERR, spibar + swseq_data.reg_ssfsc);","/* No software sequencing. */")
s = edit(s, "switch (ich_spi_rw_restricted) {", """
    if (ich_spi_rw_restricted & READ_PROT) return ERROR_FLASHROM_FATAL;
    switch (ich_spi_rw_restricted) {""")
s = edit(s,"msg_perr(\"Timed out waiting for RDID to complete.\\n\");","return;")
# Keep the raw RDID even if this flashrom version has no matching part.
# Never infer a chip from stale data after a failed RDID transaction.
lookup = "const struct flashchip *entry = flash_id_to_entry(mfg_id, model_id);"
s = edit(s, lookup, lookup + """
    // A missing entry is fine. Never disregard known conflicting geometry
    // or a device explicitly marked as unsuitable for writing or erasing.
    extern void nsr_part(const char *, const char *);
    if (entry) nsr_part(entry->vendor, entry->name);
    extern void nsr_rdid(unsigned, unsigned, int);
    nsr_rdid(mfg_id, model_id, entry && (
        entry->total_size != 16384 || entry->page_size < 64 ||
        (entry->feature_bits & (FEATURE_NO_ERASE | FEATURE_ERASED_ZERO)) ||
        entry->tested.erase == BAD || entry->tested.erase == NA ||
        entry->tested.write == BAD || entry->tested.write == NA));""")
s = edit(s, "static int ich_hwseq_probe(struct flashctx *flash)", """
int nsr_hw_read(const struct flashctx *flash, unsigned cycle, unsigned addr,
                uint8_t *out, unsigned len)
{
    const struct hwseq_data *hw = get_hwseq_data_from_context(flash);
    if (!((cycle == 5 && len && len <= 64 && addr <= 4096-len) ||
          (cycle == 6 && len == 3 && addr == 1) ||
          (cycle == 8 && len == 1 && addr == 1)))
        return -1;
    if (ich_exec_sync_hwseq_xfer(flash, HSFC_FCYCLE_MASK(cycle), addr, len,
                                 ich_generation, hw->addr_mask))
        return -1;
    ich_read_data(out, len, ICH9_REG_FDATA0);
    return 0;
}

static int ich_hwseq_probe(struct flashctx *flash)""")
s = edit(s,"ich_hwseq_get_flash_id(flash, ich_generation);","""ich_hwseq_get_flash_id(flash, ich_generation);
    extern int nsr_geometry(unsigned, unsigned, unsigned);
    if (!nsr_geometry(total_size, hwseq_data->size_comp1, hwseq_data->only_4k))
        return 0;""")
s = edit(s,".write_register\t= ich_hwseq_write_status,", ".write_register = NULL,")
s = edit(s,"erase_block = ich_hwseq_get_erase_block_size(addr,", """extern int nsr_erase(unsigned, unsigned);
    if (!nsr_erase(addr,len)) return -1;
    erase_block = ich_hwseq_get_erase_block_size(addr,""")
k = s.index("{",s.index("static int ich_hwseq_write(struct")) + 1
s = s[:k] + """
    extern int nsr_program(unsigned, unsigned);
    if (!nsr_program(addr,len)) return -1;
""" + s[k:]
s = s[:k] + edit(s[k:], "block_len = min(block_len, 256 - (addr & 0xFF));",
                 "block_len = min(block_len, 64 - (addr & 0x3F));")
p.write_text(s)

for filename in ("ichspi.c", "internal.c", "flashrom.c"):
    p = Path(filename)
    p.write_text("/* Modified by N100 SATA Recovery, 2026-12-29: restricted Intel HWSEQ. */\n"+p.read_text())
