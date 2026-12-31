# N100 SATA Recovery

**English** · [Русский](README.ru.md)

A bootable USB tool for diagnosing and restoring a missing second SATA port on Intel N100 PCs and NAS devices, including the AOOSTAR R1, Topton N1, KingNovy R1 and Chatreey N100. This project will remain in beta.

> **Don’t rush to buy a replacement SATA backplane.** If both ports used to work and the AHCI controller now reports only one (`0x01`), check the firmware settings first. Our backplane was fine. We restored the second port by correcting the firmware settings alone.

<p align="center">
  <img src="docs/n100-sata.webp" width="360" alt="Intel N100 device with the lid removed and both SATA drive bays open">
</p>

## Why we built this tool

One day, our Chatreey N100 started up without detecting the drive in the second bay. Even the BIOS could no longer see it. The first bay still worked, so we suspected the connector, the drive backplane or the motherboard.

The boot logs gave us the first clue. Across several operating systems, the AHCI controller reported just one port (`0x01`). Even with an empty bay, the second port should still have appeared. We checked the firmware and found that the lane for the second SATA port was assigned to PCIe.

We changed three bytes in the firmware descriptor and disconnected power completely. On the next boot, the controller reported two ports (`0x03`). The system detected both SATA SSDs and both NVMe drives. We repeated the test on the same board using this tool. Rolling back made the second port disappear, and applying the fix brought it back. We still don’t know what caused the original change.

## Compatibility

**Intel N150 · starting with 0.6.0-beta.8** supports SATA diagnostics and BIOS backup to USB. The tool expects AHCI `8086:54d3` and SPI `8086:54a4`. Saving a copy requires read access to the full 16 MiB chip. The tool compares two reads and verifies the saved `.nsr` file. Repair, rollback and BIOS menu changes are blocked. Tested in simulation only, pending verification on physical N150 hardware.

**Send diagnostics** opens a prefilled GitHub issue without BIOS files, raw logs, serial numbers or network addresses. Use **Copy report** when offline.

**Confirm success on GitHub** appears when you boot from the same USB drive again and the tool verifies that the second port is restored on the N100 and detects both drives. You can add a short comment without personal details. It goes only into the success report. For either report, review the draft on GitHub before submitting it publicly under your username.

We verified the repair on a **Chatreey N100 with an HCN100-MI2 V0.3 motherboard**. The AOOSTAR R1, Topton N1, KingNovy R1 and other models can ship with different boards and firmware. A model name alone cannot establish compatibility. The tool checks the controllers and firmware descriptor on your device.

If the controller already reports both ports but a drive disappears, check the drive, its power supply and its connections first. A port mask of `0x03` tells you that both ports are present. It does not tell you whether the drives work.

## How to use it

1. Download the ZIP from [Releases](https://github.com/aarpro/N100-SATA-Recovery/releases). Extract the single `.img` file and use Rufus to write it to a USB drive of at least 1 GB. This erases the USB drive.
2. Connect the device to a wired network and boot from USB. Open the address shown on the monitor in your browser (`http://<device-ip>:3333`). The panel opens in English. You can switch to Russian at the top of the page.
3. Sign in as `root` with the password `recovery`. Use an isolated network. The panel uses unencrypted HTTP, and SSH starts automatically on port 22 with the same password.
4. If the second port has disappeared and the panel shows `0x01`, select **Repair SATA**. You can cancel before confirming the write. Once the tool verifies the write, shut down the device, disconnect power for one minute and boot from USB again. Check for `0x03` and verify that the system detects both drives.

After you boot from the same USB drive, the panel checks the firmware (A or B) and confirms whether the second port is back. It lists each SATA drive by port, model and capacity. **Copy report** copies a summary for GitHub or a forum without network addresses, credentials or drive identifiers.

The panel shows link speed and warnings from the current boot log.

**Advanced BIOS menu** is experimental and available only on N100. **Check BIOS** verifies compatibility without writing. When enabling the menu, the tool saves the original value to `menu.cm01` on the USB drive. **Restore standard menu** restores that value.

If the menu was enabled manually and the file is absent, select **Disable advanced menu** after checking compatibility. After confirmation, the tool changes CMOS byte `0x6F` from `0x5A` to `0x00`. The original value is unknown in this case. Corrupt backups and backups from another device block changes. Restart and check the menu. These controls have only been tested in simulation. SATA repair works independently.

**A** is the original configuration. **B** enables the second SATA port. **Roll back SATA** restores A. The second port may disappear again after a rollback.

Before writing, the tool reads the firmware twice, compares the results and verifies a full backup. You can download `.nsr` backups from the panel or copy them from the second USB partition (FAT32). To back up the firmware without applying a fix, select **Save current BIOS**.

> Keep the device powered on throughout the write. If the write fails, you may need an external programmer to recover the board. Clearing CMOS does not undo these changes.

## Web panel before and after repair

| Before repair · `0x01` | After a full power cycle · `0x03` |
| :--- | :--- |
| [![Original settings A. Only the first SATA port is available.](docs/panel-before-en.webp)](docs/panel-before-en.webp) | [![Corrected settings B. Both SATA ports are available.](docs/panel-after-en.webp)](docs/panel-after-en.webp) |

These screenshots show version `0.6.0-beta.1` with sample data. Select an image to enlarge it.

[Test results and compatibility](docs/images.en.md) · [Build and release instructions](docs/build.en.md) · [Report your results](https://github.com/aarpro/N100-SATA-Recovery/issues/new?template=compatibility.yml)

## Warranty and liability

The software and documentation are provided as is, without warranty of any kind. Use them at your own risk. To the extent permitted by applicable law, the authors are not liable for data loss, hardware damage or other harm arising from use of the software or documentation.
