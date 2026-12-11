# Building from source

[Back to the main page](../README.md)

1. Install Rust with rustup (the x86_64-pc-windows-msvc toolchain) and the Visual Studio Build Tools with the C++ workload and CMake tools. Cargo builds and statically links SDL3 from source for direct Steam Controller support, using the same static MSVC runtime as Regaliant.
2. Run `scripts\upscalers.ps1` once. It downloads the upscalers' libraries (FSR, XeSS and NVIDIA Streamline) with their licenses into `local-data\upscalers` and checks their signatures. NVIDIA's own DLSS file is never packaged.
3. Run `scripts\package.ps1`. It builds both programs with the release settings and writes `dist\Regaliant-<version>.zip`. `-NoUpscalers` leaves the upscalers out.

`scripts\cargo.ps1 build --release` builds the programs without packaging them. The game itself is never part of the build. The programs read it from the folder you choose in the launcher.

For a disposable SDL3 controller build, push the branch to your fork, then run **Actions > SDL3 Steam Controller test release > Run workflow**. It downloads and verifies the redistributable upscalers, builds the full package on GitHub's Windows runner, and publishes a prerelease with a `Regaliant-<version>.zip` asset. As with the normal package, DLSS itself is not included; the launcher can download it with the player's consent. This workflow does not use ARC: the build requires Windows/MSVC, and Windows ARC scale sets are not officially supported.
