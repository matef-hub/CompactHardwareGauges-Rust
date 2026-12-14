![Compact Hardware Gauges: CPU and GPU gauges side by side](docs/preview-gauges.svg)

# Compact Hardware Gauges

Two small always-on-top gauges for CPU and GPU temperature and load, sitting
on your Windows desktop. One installer, one program, nothing else running.

[![Build Windows release](https://github.com/matef-hub/CompactHardwareGauges-Rust/actions/workflows/release.yml/badge.svg)](https://github.com/matef-hub/CompactHardwareGauges-Rust/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/matef-hub/CompactHardwareGauges-Rust?sort=semver&display_name=tag)](https://github.com/matef-hub/CompactHardwareGauges-Rust/releases)
[![License: MIT](https://img.shields.io/github/license/matef-hub/CompactHardwareGauges-Rust)](LICENSE)
![Windows 10 1809 or newer, 64-bit](https://img.shields.io/badge/Windows-10%20(1809%2B)%20x64-0078D6?logo=windows&logoColor=white)

The Rust edition of the [Rainmeter skin](https://github.com/matef-hub/CompactHardwareGauges):
same dials, same colours, same geometry, one program instead of four.

> **The image above is a preview, not a screenshot.** The gauges are painted by
> `src/gauge.rs`, and the preview is generated from that same geometry and colour
> code as vector SVG, so it stays sharp at any size. The readings in it
> (CPU 54 °C / 23 %, GPU 61 °C / 47 %) are illustrative, not measured.

## What it looks like

<img src="docs/preview-gauge-closeup.svg" width="360" alt="Close-up of the CPU gauge">

One dial is 116 px across: the outer arc and needle show temperature on a
20–100 °C scale, the arc along the bottom shows load, the label sits at the top,
the big number in the middle is temperature in °C, and `NN% LOAD` sits below the
divider. The two gauges sit 8 px apart, so the whole window is 240 × 116 px.

Again: **this is a rendered preview from the drawing code, not a screenshot of
the app running.** Both images are SVG, drawn from `src/gauge.rs`'s geometry and
colours, before the first Windows test.

## Why this exists

The Rainmeter original needs four separate things running together before a
single number appears: Rainmeter itself, LibreHardwareMonitor with its local web
server on `localhost:8085`, a Rainmeter plugin to read that server, and a PawnIO
driver for CPU temperature. Each one can break, update, or need configuring, and
the sensor names had to be edited by hand.

This version is one `.exe`: no Rainmeter, no LibreHardwareMonitor, no local web
server, no plugin, no sensor-name editing. The installer is a single offline file
with the app and the one driver CPU temperature needs already inside it.

## Features

| | |
| --- | --- |
| **CPU temperature** | Hottest package/core, read through the bundled PawnIO driver (Intel package/core MSRs, AMD SMN Tctl) |
| **CPU load** | Total CPU load from Win32 `GetSystemTimes` |
| **GPU temperature** | GPU core temperature from the vendor driver library: NVIDIA NVML, AMD ADL (discrete + APU integrated), Intel IGCL (integrated + Arc); if the vendor library is missing (e.g. an Intel iGPU driver without `ControlLib.dll`), falls back to the vendor-neutral WDDM perfdata query (D3DKMT, WDDM 2.4+) |
| **Any graphics card** | Adapters enumerated via DXGI, integrated included; discrete preferred by default, specific card selectable in the right-click menu; load filtered to the selected adapter |
| **GPU load** | 3D engine load from Windows performance counters (PDH `GPU Engine`, vendor-neutral, per-adapter), vendor utilization/activity as fallback |
| **Colours** | CPU cyan `99,209,229`, GPU green `154,214,75` |
| **Warning colours** | The accent turns amber at CPU 70 °C / GPU 75 °C, red at CPU 85 °C / GPU 88 °C |
| **Dial** | 116 px, 20–100 °C over a 254° sweep starting at 143°, main scale marks at 20/40/60/80/100, load arc along the bottom |
| **Refresh** | Every 3 seconds |
| **Missing readings** | Shown as `N/A` with the reason under it; details in `%LOCALAPPDATA%\CompactHardwareGauges\diagnostics.log`. Values are never faked |
| **Windows** | Each gauge is its own borderless, transparent window — drag CPU and GPU separately anywhere, always-on-top by default, no taskbar button |
| **Remembers** | Each gauge's own position and size, selected GPU and always-on-top, in `%APPDATA%\CompactHardwareGauges\config.txt` |
| **Right-click** | Fixed-size options menu (never scales with the gauge): that gauge's size (slider/presets, or mouse wheel), graphics-card selection, always-on-top, reset positions side by side, restart as administrator, diagnostics log, exit |

## Install

Download `CompactHardwareGauges-Setup.exe` from
[Releases](https://github.com/matef-hub/CompactHardwareGauges-Rust/releases) and
run it. It is one file and needs no internet connection: the app and the CPU
temperature driver are both inside it.

Setup offers two install modes:

| | **All users (administrator)** | **Only for me (no administrator rights)** |
| --- | --- | --- |
| Default | Yes | No, you pick it in the install-mode dialog |
| Windows prompt | One UAC prompt at install | None |
| Installs to | `Program Files` | Your own profile |
| PawnIO driver | Installed (checkbox, ticked by default) | Skipped |
| CPU temperature | Works | Shows `N/A` |
| Everything else | Works | Works |
| "Start with Windows" | Elevated scheduled task at logon, no UAC prompt each time | Plain `Run` entry |

**Requirements:** Windows 10 version 1809 (build 17763) or newer, 64-bit. There
is nothing else to install and no internet connection is needed: the exe uses
only Windows system DLLs, plus the GPU vendor's driver library when it is
present.

Why the driver exists at all: Windows does not expose CPU temperature to normal
programs, so reading it needs kernel-mode access to model-specific registers.
PawnIO is a signed driver that provides exactly that. GPU temperature and both
load readings need no driver, and no administrator rights.

## Troubleshooting

**"Windows protected your PC" (SmartScreen).** The installer is not code-signed
yet, so SmartScreen warns about an unknown publisher. Choose **More info** →
**Run anyway**. Signing the exe is on the list, not done yet.

**CPU temperature shows `N/A`.** One of these:

- You chose the per-user install, so the driver was skipped.
- The app is not running as an administrator. The PawnIO device can only be
  opened by administrators.
- The PawnIO driver or its module is missing or failed to load. The app retries
  with a backoff and shows `N/A` in the meantime.
- Your CPU is not covered by the bundled modules (Intel MSR and AMD Family 17).

**GPU temperature shows `N/A`.** The reason is printed under the `N/A`, and
`%LOCALAPPDATA%\CompactHardwareGauges\diagnostics.log` (right-click → Open
diagnostics log) records which adapters were found and which vendor library
paths were tried. NVIDIA needs `nvml.dll` (System32 on DCH drivers, the NVSMI
folder on older/standard drivers — both are searched), AMD needs
`atiadlxx.dll`, Intel needs `ControlLib.dll`; all ship with the graphics
driver. On multi-GPU machines, check the right-click graphics-card selection.

**What actually needs administrator rights?** Only the CPU temperature path:
installing the PawnIO driver, and opening its device at run time. CPU load, GPU
load, GPU temperature, the window itself and the config file all work without
admin rights.

**The app starts but nothing is visible.** It is a borderless transparent window
with no taskbar button. Look for the dials near where they were last placed, or
delete `%APPDATA%\CompactHardwareGauges\config.txt` to let Windows place it again.

## Architecture

- **UI** — `eframe`/`egui` with custom painting in `src/gauge.rs`: one
  borderless, transparent, always-on-top window, redrawn from scratch every
  frame.
- **Sensor thread** — polls all four values every 3 s and sends them to the UI
  over a channel. Every value is an `Option`; `None` renders as `N/A`.
- **CPU load** — Win32 `GetSystemTimes` deltas. No driver, no performance-counter
  setup.
- **GPU load** — PDH `\GPU Engine(*engtype_3D)\Utilization Percentage` summed
  over the selected adapter's engines (matched by LUID, vendor-neutral),
  vendor utilization/activity as fallback.
- **GPU temperature** — vendor library loaded at run time (no link-time
  dependency): NVML (`nvml.dll`, System32 + NVSMI paths), AMD ADL
  (`atiadlxx.dll`, Overdrive6/N/5), Intel IGCL (`ControlLib.dll` temperature
  sensors). Adapters come from DXGI enumeration.
- **CPU temperature** — the PawnIO driver's documented IOCTL protocol: vendor
  detected by CPUID, Intel reads TjMax and the package therm status, AMD reads
  SMN Tctl. Any failure, or an implausible value, yields `N/A`.
- **Config** — `key=value` lines in `%APPDATA%\CompactHardwareGauges\config.txt`.
- **Installer** — Inno Setup, built by CI: app, PawnIO installer and signed
  modules in one offline `Setup.exe`, with every upstream download pinned and
  SHA256-verified at build time.

Old and new, side by side:

| | Rainmeter original | This version |
| --- | --- | --- |
| What you install | Rainmeter, LibreHardwareMonitor, a Rainmeter plugin, PawnIO | One installer |
| What must be running | Rainmeter + LibreHardwareMonitor's local web server | One `.exe` |
| Configuration | Edit `DeviceName` per sensor, matching your hardware | Auto-detected |
| Where readings come from | A local HTTP server on `localhost:8085` | The OS and the GPU driver directly |
| Data path | Driver → web server → plugin → skin | Driver → app |
| Installer | Manual, several steps | One file, offline |

## Build from source

```powershell
cargo build --release
```

That produces a single `CompactHardwareGauges.exe`. The full installer,
including the PawnIO driver, is built by GitHub Actions on a Windows runner — see
[`.github/workflows/release.yml`](.github/workflows/release.yml) and
[`PLAN.md`](PLAN.md).

## Status

Early development. First real Windows test (Xeon W3680 + GTX 750 Ti): gauges
and both loads worked, both temperatures showed `N/A` — NVML was loaded by
bare name only (older drivers keep `nvml.dll` in the NVSMI folder, not
System32) and the installer launched the app non-elevated. Both are fixed;
colours, size/gap/order controls and any-GPU support (DXGI enumeration, AMD
ADL, Intel IGCL, per-adapter load, GPU selection) were added in the same
pass. The AMD/Intel temperature paths are implemented from the public SDK
signatures but not yet verified on AMD/Intel hardware. Readings that cannot
be read are shown as `N/A` with a reason; values are never faked.
[`PLAN.md`](PLAN.md) has the architecture and the honest verification status.

## License

MIT — see [LICENSE](LICENSE). The installer bundles third-party components: the
PawnIO driver (GPL-2.0) and its modules (LGPL-2.1). Their licenses and links are
in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), and the texts are installed
with the app under `licenses`.
