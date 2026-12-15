<p align="center">
  <img src="port/AppIcon.icon/Assets/metalcode.png" alt="MetalCode" width="128" height="128">
</p>

<h1 align="center">MetalCode</h1>

<p align="center">
  Apple Silicon tuned native build of RSCode (Visual Studio Code 1.150.0 rebuilt in Rust on GPUI)
</p>

<p align="center">
  <a href="#apple-silicon-multi-session-benchmark">Multi-Session Benchmark</a>
  &nbsp;·&nbsp;
  <a href="#benchmark">Single-Session Benchmark</a>
  &nbsp;·&nbsp;
  <a href="#coverage">Coverage</a>
  &nbsp;·&nbsp;
  <a href="#macos-build-and-sync">macOS Build &amp; Sync</a>
</p>

![RSCode with the VS Code source open, dark theme](port/assets/screenshot.png)

MetalCode is a macOS Apple Silicon focused fork of [RSCode](https://github.com/rokartur/rscode), which rebuilds VS Code 1.150.0 as a native Rust app on [GPUI](https://www.gpui.rs) with VS Code's unmodified extension host running on Bun. This build adds single-process multi-window IPC, Cold Session Freeze with real Metal IOSurface reclamation, Apple Silicon P/E-core QoS routing, Bun extension host tuning, a native Mission Control Welcome page, a VS Code extension sync tool, and a 6-session macOS footprint benchmark harness.

## Apple Silicon Multi-Session Benchmark

Measured across 6 simultaneous real repositories (`UglyFeed`, `agssh`, `aidlp`, `ai-dependency-guard`, `ai-security`, `private-repo`) on a 16 GB Apple M4 Pro MacBook using `SESSIONS=6 port/tools/bench` (`footprint -p <pid> --swapped` and `proc_pid_rusage` `RUSAGE_INFO_V6`, full history in [port/results/macos-sessions-history.jsonl](port/results/macos-sessions-history.jsonl)):

| Metric | Baseline (Sprint 0) | MetalCode Extreme (Sprint 12) | Delta |
|---|---:|---:|---:|
| Total physical footprint (6 sessions) | 1191.2 MiB | **356.0 MiB** | **-70.1%** |
| Marginal footprint per session (mean / median) | 197.5 MiB | **31.4 / 31.0 MiB** | **-84.1%** |
| Total RSS (6 sessions) | 1734.4 MiB | **430.5 MiB** | **-75.2%** |
| Swap used | 157.2 MiB | **0.0 MiB** | **-100%** |
| Idle CPU (15 s settle) | 4.20 % | **0.96 %** | **-77.1%** |
| E-core / P-core instruction split in idle | n/a | **89.6 % E-core / 10.4 % P-core** | E-core bound |
| Active processes (6 open windows) | 13 | **2** (`main` + 1 `bun`) | **-84.6%** |
| Packaged `.app` bundle / main binary | 347 MB / 77 MB | **326 MB / 54 MB** | **-21 MB / -23 MB** |

Key Apple Silicon optimizations included in this branch:

- **Single-process multi-window IPC**: short Unix domain socket handoff keeps all open workspaces in one process sharing `MTLDevice`, `MTLLibrary`, pipeline states, glyph `MetalAtlas`, `WKProcessPool`, and cached extension tables (`color_themes`, `default_keybindings`, `command_palette::menu`, `config::Registry`).
- **Cold Session Freeze with Never-Freeze guards**: unfocused background windows without dirty editors, active terminals, or debug sessions release their Bun extension host, shrink `CAMetalLayer` drawables to `1x1` with a synchronous front-buffer flush, and reclaim `MALLOC_SMALL` pages via `malloc_zone_pressure_relief` (`MADV_FREE_REUSABLE`), thawing transparently on focus.
- **GPU and TileCache discipline**: `maximumDrawableCount = 2`, `TileCache` capped at `16 MiB` (eliminating `49 MiB` of unmapped graphics pages), `MTLPurgeableState::Volatile` instance buffers, `framebufferOnly = true`, tight `autoreleasepool` scopes, and adaptive ProMotion frame pacing.
- **Darwin kernel and CPU tuning**: `pthread_set_qos_class_self_np` P/E-core separation, `os_unfair_lock`, `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE`, Mach VM `VM_FLAGS_PURGABLE` cache, ARMv8 hardware CRC32C, Apple `libcompression` LZ4, `F_NOCACHE` for reads over 4 MiB, APFS `clonefile`, and bounded PTY channels.
- **Extension Host optimization**: minified `bootstrap-exthost.js` without inline sourcemaps, Bun `--smol` and `BUN_JSC_useFTLJIT=0`, post-startup `Bun.gc(true)`, and `PRIO_DARWIN_BG` background throttling.
- **MetalCode UX and tooling**: dedicated titanium `<M>` AppIcon, Mission Control Welcome page with live runtime pills and installed tool cards, and `port/tools/sync-vscode-extensions` for APFS CoW mirroring of `~/.vscode/extensions` into `~/.metalcode/extensions`.

## macOS Build and Sync

```sh
# 1. Build minified extension host bundle
bun port/tools/build-exthost

# 2. Build Apple Silicon extreme binary (fat LTO, codegen-units=1, target-cpu=native)
RUSTFLAGS="-C target-cpu=native" LIBGHOSTTY_VT_SYS_CPU=native \
  cargo build --manifest-path native/Cargo.toml --locked --profile release-osx-extreme -p app --bin rscode

# 3. Package, sign, and install /Applications/MetalCode.app + ~/.local/bin/metalcode
PROFILE=release-osx-extreme bun port/tools/package-app
port/tools/deploy-macos-fleet --local

# 4. Sync installed VS Code extensions into ~/.metalcode/extensions (APFS CoW)
port/tools/sync-vscode-extensions --all

# 5. Run the 6-session macOS footprint benchmark and update the Desktop HTML report
SESSIONS=6 RSCODE_FREEZE_DELAY_MS=2000 port/tools/bench
```

## Upstream RSCode Overview

VS Code 1.150.0 rebuilt as a native app in Rust on [GPUI](https://www.gpui.rs). The workbench, editor and services are Rust; extensions run unchanged in VS Code's own extension host, on Bun. Same look, keyboard, mouse, settings and extension API, checked part by part against the upstream source. Not a fork of VS Code itself: this repository holds the port only, and VS Code is a plain checkout of its release tag that the build reads and never edits.

Extensions come from Open VSX, and more VS Code galleries can be added as stores.

Builds for macOS, Linux and Windows.

## Benchmark

Opening the VS Code 1.150.0 source (22,408 files) with warm caches, median of 5 runs, RSCode at commit 434858bad42 (PR #511):

| | RSCode 434858bad42 | VS Code 1.150.0 | Zed 1.32.0 |
|---|---|---|---|
| Window with the folder | **0.57 s** | 0.72 s | 0.66 s |
| Ready (CPU settled) | **2.3 s** | 12.2 s | 2.4 s |
| Peak memory (footprint, all processes) | 223 MiB | 1203 MiB | **162 MiB** |
| Peak memory (RSS, all processes) | 343 MiB | 2024 MiB | **276 MiB** |
| Memory at 90 s (footprint, all processes) | 200 MiB | 716 MiB | **146 MiB** |
| CPU time until ready | **1.3 s** | 9.2 s | 1.9 s |
| Idle CPU, 60 to 90 s after launch | 0.7 % of a core | **0.6 %** of a core | 0.7 % of a core |
| Quit | **0.14 s** | 1.20 s | 0.28 s |

The latest release, RSCode 1.150.0.1, in the same run:

| | RSCode 1.150.0.1 | VS Code 1.150.0 | Zed 1.32.0 |
|---|---|---|---|
| Window with the folder | **0.56 s** | 0.72 s | 0.66 s |
| Ready (CPU settled) | **2.3 s** | 12.2 s | 2.4 s |
| Peak memory (footprint, all processes) | 232 MiB | 1203 MiB | **162 MiB** |
| Peak memory (RSS, all processes) | 342 MiB | 2024 MiB | **276 MiB** |
| Memory at 90 s (footprint, all processes) | 208 MiB | 716 MiB | **146 MiB** |
| CPU time until ready | **1.3 s** | 9.2 s | 1.9 s |
| Idle CPU, 60 to 90 s after launch | **0.4 %** of a core | 0.6 % of a core | 0.7 % of a core |
| Quit | **0.13 s** | 1.20 s | 0.28 s |

Release builds with default settings, the same built-in extensions in RSCode and VS Code, AI features off in VS Code and Zed (RSCode leaves them out), on a Mac Studio (M1 Max, 32 GB, macOS 27) with no other build running (1-minute load 2.9 to 8.3), VS Code and Zed their newest releases on 2026-12-14. All are measured from outside the same way: [`port/tools/bench`](port/tools/bench) runs it, and [port/results/benchmark.md](port/results/benchmark.md) has the method, the raw samples and the command. RSCode's ready is bimodal, about 1.1 or 2.8 s, so its median moves between runs.

## Coverage

<!-- coverage:start -->
**633 of 633 items done (100%).** 442 of the 442 parts of VS Code 1.150.0 the port covers match upstream 1:1. 156 more parts are left out on purpose. A part is one upstream folder: a feature, a service or a built-in extension; a work item is one row of a milestone's work (Linux, Windows, the uplift). Both are counted from the port's ledger, [port/ledger.md](port/ledger.md) and [port/ledger/](port/ledger).

```mermaid
%%{init: {"theme": "base", "themeVariables": {"pie1": "#2da44e", "pie2": "#d4a72c", "pie3": "#cf222e", "pie4": "#8c959f", "pieStrokeColor": "#ffffff", "pieOuterStrokeColor": "#ffffff", "pieSectionTextColor": "#ffffff", "pieLegendTextColor": "#8c959f", "pieTitleTextColor": "#8c959f"}}}%%
pie showData
    "Matches VS Code 1:1" : 442
    "Works, with open gaps" : 0
    "Work items still open" : 0
    "Left out on purpose" : 156
```

<details><summary>By area</summary>

| What | Matches 1:1 | With gaps | Left out | Done |
|---|---:|---:|---:|---|
| Platform services: files, configuration, keybindings, windows, updates | 69 | 0 | 43 | `████████████████████` 100% |
| Workbench features: debug, Git, terminal, search, settings, extensions view | 73 | 0 | 34 | `████████████████████` 100% |
| Workbench services: editors, views, layout, themes, storage | 67 | 0 | 30 | `████████████████████` 100% |
| Built-in extensions: languages, themes, Git, Markdown, npm | 90 | 0 | 6 | `████████████████████` 100% |
| Extension API: the calls extensions make into the editor | 59 | 0 | 31 | `████████████████████` 100% |
| Editor features: find, folding, suggest, hover, multi-cursor | 57 | 0 | 3 | `████████████████████` 100% |
| Window parts: title bar, activity bar, side bar, panel, status bar | 12 | 0 | 2 | `████████████████████` 100% |
| Extension host: runs unmodified VS Code extensions | 7 | 0 | 0 | `████████████████████` 100% |
| Base library | 0 | 0 | 5 | all left out |
| Whole-app checks: look, memory, no telemetry, Open VSX gallery | 5 | 0 | 0 | `████████████████████` 100% |
| Text editor core: model, view, cursor | 2 | 0 | 2 | `████████████████████` 100% |
| Port-only features: settings import from VS Code | 1 | 0 | 0 | `████████████████████` 100% |
| **All** | **442** | **0** | **156** | `████████████████████` 100% |

"Matches 1:1" means upstream's tests or a named check against VS Code pass. No part works with open gaps.

| Milestone work | Done | Open | Progress |
|---|---:|---:|---|
| M23 Linux | 29 | 0 | `████████████████████` 100% |
| M24 Windows | 36 | 0 | `████████████████████` 100% |
| M21 uplift | 54 | 0 | `████████████████████` 100% |
| M29 uplift | 72 | 0 | `████████████████████` 100% |

</details>
<!-- coverage:end -->

Left out on purpose: AI features, Microsoft services, telemetry, remote and tunnels, by decision ([port/notes.md](port/notes.md)), and upstream's test infrastructure and the Electron process, IPC and DOM layers the native app replaces.

## Translation

<!-- translation:start -->
**1534 of 3162 UI strings of the port go through the display language (48%).** The port takes its translations from the language packs of the 13 languages VS Code 1.150.0 ships, the latest on Open VSX. The rest of the UI shows English in every language. A UI string is a string the port shows that equals one of upstream's `localize` messages.

| Language | Pack | Translated |
|---|---|---|
| 中文(繁體) (zh-tw) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| 中文(简体) (zh-cn) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| 日本語 (ja) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| 한국어 (ko) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| Deutsch (de) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| français (fr) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| español (es) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| русский (ru) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| italiano (it) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| português (Brasil) (pt-br) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| Türkçe (tr) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| čeština (cs) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
| polski (pl) | 1.148.0 | `█████████░░░░░░░░░░░` 47% |
<!-- translation:end -->

## Cost

The port was written by AI agents in 1,997 sessions, coordinators and their subagents, from 2026-11-23 to 2026-12-11: 145,096 model calls, 18.7 billion tokens.

| Model | Calls | Input | Cache read | Cache write | Output | Cost |
|---|---:|---:|---:|---:|---:|---:|
| Claude Opus 5.5 | 135,350 | 0.27 M | 17,009 M | 1,034 M | 68.6 M | $10,055 |
| Claude Mythos 5.2 | 2,159 | 0.0046 M | 192.4 M | 14.4 M | 2.4 M | $310 |
| Claude Fable 5.2 | 227 | 0.0005 M | 49.7 M | 2.4 M | 0.2 M | $42 |
| Claude Haiku 5.5 | 5,793 | 89.0 M | 48.7 M | 14.9 M | 10.1 M | $25 |
| GPT-6 Luna | 1,567 | 5.4 M | 126.1 M | 0 | 0.7 M | $2 |
| **All** | **145,096** | **95 M** | **17,426 M** | **1,066 M** | **81.8 M** | **$10,434** |

Counted from the agent session logs, each call once; cost at OpenRouter list prices per token type, long-prompt tiers and 1-hour cache writes included. Prompt caching does most of the saving: the 17.4 billion cache-read tokens cost $3,452, at full input price they would cost $70,000.

## Download

[Releases](https://github.com/rokartur/rscode/releases):

- macOS: `darwin-arm64` for Apple silicon, `darwin-x64` for Intel. Signed, notarized, updates itself. Or install with [Homebrew](https://brew.sh): `brew install --cask rscode`.
- Linux: `linux-x64` and `linux-arm64` archives (`.tar.gz`) and AppImages (`.AppImage`), glibc 2.39 or newer: Ubuntu 24.04, Debian 13, with WebKitGTK 4.1, GTK 3 and OpenSSL 3 installed (Ubuntu, Debian: `sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0t64 libssl3t64`; Fedora: `sudo dnf install webkit2gtk4.1 gtk3 'libssl.so.3()(64bit)'`). A preview: webviews in X11 sessions only (WebKitGTK 4.1), no self-update, the rest in the "M23 Linux" rows of [port/ledger.md](port/ledger.md).
- Windows: `win32-x64` and `win32-arm64` user setups (`RSCodeUserSetup-<arch>-<version>.exe`) and zips. Unsigned, so SmartScreen warns on the first run. The user setup adds `rscode` to PATH and updates itself; the zip links to the download.
- Nix: [flake.nix](flake.nix) packages the Linux archives and moves to each release once that release builds ([update-flake.yml](.github/workflows/update-flake.yml)). Run it with `nix run github:rokartur/rscode`, or install `packages.<system>.default` from a NixOS or Home Manager configuration.

## Build

Rust (stable) with [cargo-gc](https://cargo-gc.leostera.dev) 0.2.0, [Bun](https://bun.sh) 1.4.5, Node.js 24 and [Zig](https://ziglang.org) 0.17 (it builds the terminal's libghostty-vt):

```sh
git clone --branch 1.150.0 --depth 1 https://github.com/microsoft/vscode upstream
(cd upstream && npx -y pnpm@12.16.0 install && npx -y pnpm@12.16.0 run compile)
cargo install cargo-gc --version 0.2.0 --locked
bun port/tools/build-exthost
(cd native && cargo gc build --release -p app)
native/target/release/rscode
```

[CI](.github/workflows/ci.yml) runs the ledger, README coverage and license checks, and `cargo test --workspace` on macOS arm64 and Linux x64 and arm64, on every push to main and pull request. Windows runs by hand in [windows.yml](.github/workflows/windows.yml) while it is paused.

`port/tools/package-app` (macOS) and `port/tools/package-linux` make the release app. How the work is tracked and checked: [CONTRIBUTING.md](CONTRIBUTING.md). Security issues: [SECURITY.md](SECURITY.md). Community rules: [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## License

[Apache-2.0](LICENSE.txt): the port by Artur Rok, derived from VS Code by Microsoft, whose MIT notice [NOTICE.txt](NOTICE.txt) keeps. Third-party notices: VS Code's `ThirdPartyNotices.txt` in `upstream/`, which the packaged app ships with the licenses of the packages it adds.

<sub>Not affiliated with Microsoft. Visual Studio Code is a trademark of Microsoft.</sub>
