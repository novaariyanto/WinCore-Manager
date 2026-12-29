# Building WinCore Manager on Windows

## Requirements

| Tool | Version used for 1.0.0 | Notes |
| --- | --- | --- |
| Windows | 10 22H2 (19045) x64 | Windows 11 works the same |
| Rust | 1.101.0 stable, `x86_64-pc-windows-msvc` | install with rustup (`rustup-init.exe`), add `rustfmt`, `clippy` |
| MSVC Build Tools | Visual Studio Build Tools 2026, workload "Desktop development with C++" (VCTools) | includes the linker |
| Windows SDK | 10.0.26100.0 | installed with the VCTools workload |
| Node.js | 20.x LTS (20.20.2 used) | vitest 4 is used because vitest 5 requires Node 22 |
| WebView2 Runtime | Evergreen | preinstalled on Windows 11 / current Windows 10 |

The Tauri bundler downloads NSIS and the WiX Toolset 3 automatically from their official GitHub releases
the first time `tauri build` runs.

### Installing the toolchain (what was done on the build machine)

```powershell
# Rust
Invoke-WebRequest https://win.rustup.rs/x86_64 -OutFile rustup-init.exe
.\rustup-init.exe -y --default-toolchain stable --profile minimal -c rustfmt -c clippy

# Visual Studio Build Tools (C++ workload)
Invoke-WebRequest https://aka.ms/vs/stable/vs_buildtools.exe -OutFile vs_buildtools.exe
.\vs_buildtools.exe --quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended
```

## Commands

```powershell
npm ci                       # frontend dependencies
npm run typecheck            # TypeScript
npm run lint                 # ESLint
npm test                     # vitest unit tests
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --lib             # backend unit + integration tests (see TEST_REPORT.md)
cd ..
npm run tauri build          # release exe + NSIS setup + MSI
powershell -ExecutionPolicy Bypass -File scripts\package-portable.ps1   # portable zip, source zip, copies installers
powershell -ExecutionPolicy Bypass -File scripts\checksums.ps1          # SHA256SUMS.txt + Authenticode status
```

Build outputs:

* `src-tauri\target\release\WinCoreManager.exe`
* `src-tauri\target\release\bundle\nsis\WinCore Manager_<ver>_x64-setup.exe`
* `src-tauri\target\release\bundle\msi\WinCore Manager_<ver>_x64_en-US.msi`
* `release\` — renamed copies, portable zip, source zip, `SHA256SUMS.txt`

## ARM64

```powershell
rustup target add aarch64-pc-windows-msvc
# VS Build Tools: add component Microsoft.VisualStudio.Component.VC.Tools.ARM64
npx tauri build --target aarch64-pc-windows-msvc --bundles nsis
powershell -File scripts\package-portable.ps1 -Arch arm64 -Target aarch64-pc-windows-msvc
```

The ARM64 build is configured in `.github/workflows/release.yml` but was not built or tested for 1.0.0.

## Code signing

Only with an official certificate:

```powershell
powershell -File scripts\sign.ps1 -Thumbprint <SHA1 thumbprint of your code-signing certificate>
powershell -File scripts\checksums.ps1
```

## Publisher name

The publisher is configured in `src-tauri/tauri.conf.json` (`bundle.publisher`, `bundle.copyright`) and
shown in About. Change it there before building.
