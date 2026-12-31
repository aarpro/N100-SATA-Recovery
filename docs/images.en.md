# Second SATA port test results and compatibility

**English** · [Русский](images.md) · [Back to the project](../README.md)

On our **Chatreey N100 with an HCN100-MI2 V0.3 motherboard**, HSIO lane 11 was assigned to PCIe. We tested version `0.5.11` on this board, disconnecting power completely after each change. We checked the AHCI port mask at the next boot.

| Configuration | AHCI port mask after power-up | Available ports |
|---|---|---|
| B · Corrected settings at the start of the test | `0x03` | 0 and 1 |
| B → A · Rolled back to the original settings | `0x01` | 0 |
| A → B · Reapplied the fix | `0x03` | 0 and 1 |

The tool checks for an Intel N100 processor, exactly one matching AHCI controller (`8086:54d3`) and exactly one matching SPI controller (`8086:54a4`). It also checks the device ID and the bootable USB drive. The BIOS date and the board model reported by DMI alone cannot establish compatibility.

## SPI flash compatibility

Starting with `0.6.0-beta.3`, the tool checks the flash chip's SFDP table instead of requiring a particular manufacturer or model. The N100 controller and the chip must agree on a single 16 MiB device with 4 KiB sector erase and support for 64-byte writes. A compatible chip can pass even if it is missing from the flashrom database.

If SFDP is unavailable, inconsistent or incompatible, you can still save the current BIOS when reading works. The diagnostics show the JEDEC ID and the reason for the restriction. `check=SFDP profile=supported` confirms chip compatibility only. The firmware and write permissions are checked separately.

## Firmware descriptor

The four factory images we examined for the N100 have identical first 4,096 bytes. The full images differ. **Never flash one board with another board’s firmware.** This profile does not cover the Intel N150.

**Intel N150 · starting with 0.6.0-beta.8** supports SATA diagnostics and BIOS backup to USB. The tool expects AHCI `8086:54d3` and SPI `8086:54a4`. Saving a copy requires read access to the full 16 MiB chip. The tool compares two reads and verifies the saved `.nsr` file. Repair, rollback and BIOS menu changes are blocked. Tested in simulation only, pending verification on physical N150 hardware.

| Configuration | SHA-256 of the first 4,096 bytes |
|---|---|
| A · Original | `1c893a3108aae0d358ff3cd54335dd2fad3e1938d8102ab83ffa8663753ce6b4` |
| B · Corrected | `e4e00a310f44712527731c6537bfdc021b84b149bc488a17c74f1f1b24ed7178` |

The A → B fix changes only three bytes. All offsets and values below are hexadecimal.

| Offset | A · Original | B · Corrected |
|---|---|---|
| `0x128` | `03` | `00` |
| `0x1FA` | `0C` | `07` |
| `0x1FC` | `1F` | `13` |

After writing the first sector, the tool reads back all 16 MiB and verifies that every other byte is unchanged.

For the first rollback, the tool can reconstruct A from the current firmware if it recognizes B. Keep the backups and logs on the same USB drive for subsequent operations.

## Factory images for offline tests

Download the firmware packages from [Chatreey](https://www.chatreey.com/support/nas-mini-pc/) and [AOOSTAR](https://aoostar.com/pages/drives-systems). For the [optional tests](build.en.md#optional-tests-with-factory-images), extract the firmware images and name them as shown below. The file order in [tests/n100.rs](../tests/n100.rs) matches the checksum list in [src/lib.rs](../src/lib.rs).

| File | Device | Factory package |
|---|---|---|
| `0.bin` | Chatreey NAS N100 | `NAS_N100_CH_win.zip` |
| `1.bin` | AOOSTAR R1 N100 | `R1 N100 1116 BIOS.rar` |
| `2.bin` | AOOSTAR R1 N100 | `R1 N100 BIOS.7z` |
| `3.bin` | AOOSTAR WTR Pro N100 | `WTR PRO N100 BIOS.rar` |

Matching descriptors do not prove that the boards use the same physical wiring. The bootable USB image does not include these factory firmware files.
