# Build and release instructions

[Русский](build.md) · **English** · [Back to the project](../README.en.md)

The [GitHub Actions workflow](https://github.com/aarpro/N100-SATA-Recovery/actions/workflows/check.yml) runs on pushes to `main` and on pull requests. A standard build produces a ZIP with a single `.img` file at the top level. The run summary contains the download link and the SHA-256 checksum of the image.

## Prepare a beta release

1. Choose an unused version number. For example, to move from `0.6.0-beta.1` to `0.6.0-beta.2`, run the following command from the repository root.

   ```sh
   python3 scripts/version.py 0.6.0-beta.2
   ```

   Run `python3 scripts/version.py` without arguments to check that the version matches across files. Commit the changes to `main`.

2. Open the [workflow](https://github.com/aarpro/N100-SATA-Recovery/actions/workflows/check.yml), select **Run workflow**, choose `main` and enable the option to create a draft release (`draft`). Start the workflow.
3. Wait for the tests to finish. GitHub checks the ZIP contents and verifies the checksum of the extracted image. It then creates a [draft release](https://github.com/aarpro/N100-SATA-Recovery/releases) marked as a pre-release.
4. Review the release notes and test the image on the device before publishing manually. The workflow attaches only the ZIP containing the IMG. The release notes include SHA-256 checksums for both files.

## Build and test locally

Install the Ubuntu 26.04 packages listed in the [workflow file](../.github/workflows/check.yml). You also need Rust with the `x86_64-unknown-linux-musl` target, Go, Python and Chromium. Run the build script from the repository root.

```sh
bash scripts/build.sh
```

The build writes the image and its checksum to `target/review/live/`. Virtual machines test UEFI and legacy BIOS boot, the web panel, SSH and backup storage on FAT32. The automated tests simulate firmware operations.

The build uses Alpine Linux x86-64, flashrom 1.4.0 and pciutils 3.13.0. The [image builder](../live/build.sh), [base image download script](../live/ci.sh) and [SPI helper build script](../scripts/build-io.sh) specify the download URLs and checksums.

The build saves the SPI helper’s source files and license notices in `target/review/io/source/`. Before public distribution, check that you have the corresponding source code and license notices for all components in the image.

## Optional tests with factory images

Place the four [factory images](images.en.md#factory-images-for-offline-tests) in one directory and name them `0.bin` through `3.bin` in the order shown in the table. Set `N100_FIXTURES` to that directory, then run the two optional tests from the repository root.

```sh
export N100_FIXTURES=/path/to/firmware
cargo test --locked --test n100 -- --ignored
```
