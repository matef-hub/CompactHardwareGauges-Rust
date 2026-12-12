# Plan — Compact Hardware Gauges, standalone Rust edition

## Goal

Replace the Rainmeter skins (which need Rainmeter + LibreHardwareMonitor's
web server on `localhost:8085` + a Rainmeter plugin + the PawnIO driver,
all kept running) with **one Rust program**: user runs one installer,
gauges appear, done. Nothing else to install, configure, or keep running.

Decision already made by Mohamed: the CPU-temperature kernel driver
(PawnIO) is **bundled inside the installer and installed automatically**,
rather than dropping CPU temperature.

## What the original does (preserved)

Two 116 px gauges side by side (CPU cyan `99,209,229`, GPU green
`154,214,75`), dark dial with bezel, ticks and 20/40/60/80/100 scale
marks. Outer arc + needle = temperature over a 20–100 °C dial
(143° start, 254° sweep); lower arc = load %. Accent turns amber/red at
CPU 70/85 °C and GPU 75/88 °C. Refresh every 3 s. Unavailable reading
shows `N/A`. Draggable, always-on-top, position remembered, starts
upper-right of the primary display.

## Architecture

- **UI**: `eframe`/`egui` (glow), one borderless transparent
  always-on-top draggable window, custom-painted gauges matching the
  original geometry/colours. Chosen over raw `windows` + Direct2D: same
  single-exe result, far less code for this simple 2D drawing.
- **CPU load**: Win32 `GetSystemTimes` deltas. No driver. ✅ implemented
- **GPU load**: PDH `\GPU Engine(*engtype_3D)\Utilization Percentage`
  summed (vendor-neutral), NVML utilization as fallback. ✅ implemented
- **GPU temperature**: NVML (`nvml.dll` from the NVIDIA driver) loaded
  dynamically — no link-time dependency; absent GPU/driver → `N/A`.
  ✅ implemented for NVIDIA. AMD ADL (`atiadlxx.dll`) is stubbed in the
  same shape; needs an AMD Windows machine to verify.
- **CPU temperature**: impossible from user mode (MSR/SMN access needs a
  kernel driver — this is a Windows platform fact, not a missing API).
  Path: installer silently installs the signed **PawnIO** driver
  (`PawnIO_setup.exe -install -silent`, official installer fetched from
  `namazso/PawnIO.Setup` releases at build time) and ships the signed
  `IntelMSR.bin` / `AMDFamily17.bin` modules. App-side module execution
  is designed in `src/sensors/cpu_temp.rs` but **not yet implemented** —
  it must be developed/tested on real Windows hardware; until then CPU
  temperature honestly shows `N/A`. Readings are never faked.
  - Open design point to verify on Windows: the PawnIO device is
    admin-only by default. Options: (a) installer configures device
    access for the user, (b) a tiny elevated helper service reads MSRs
    and serves the gauge over a local pipe, (c) app runs elevated
    (worst for autostart UX). Decide during Windows bring-up.
- **Config**: window position + always-on-top in
  `%APPDATA%\CompactHardwareGauges\config.txt`.
- **Installer**: Inno Setup (`installer/CompactHardwareGauges.iss`) —
  app + PawnIO modules + silent driver install + optional autostart.
  One admin prompt at install time; driver failure is non-fatal.
- **CI**: GitHub Actions `windows-latest` builds the release exe,
  fetches PawnIO, builds the installer, uploads artifacts; `v*` tags
  publish a GitHub Release. This is how we get a real Windows binary —
  the dev environment here is Linux and cannot run/test Windows exes.

## What is truly dependency-free

- End user: **one installer**. No Rainmeter, no LibreHardwareMonitor, no
  web server, no plugin, no manual sensor-name configuration (hardware
  is auto-detected; the original required editing `DeviceName`).
- The exe itself depends only on Windows system DLLs + (optionally, if
  present) the GPU vendor's driver library loaded at runtime.
- The one bundled third-party piece is the PawnIO driver, installed
  automatically by our installer — invisible to the user after setup.

## Repository

- New repo: **`CompactHardwareGauges-Rust`**, **private** (original is
  private). The original `CompactHardwareGauges` stays untouched.

## Verification status

- ✅ Original repo read fully (skins, `Variables.inc`, installer scripts).
- ✅ `cargo check --target x86_64-pc-windows-gnu` passes, zero warnings
  (Rust 1.100.1 installed via rustup for this; host Linux check fails
  inside `winit` for missing Linux GUI libs — irrelevant, target is
  Windows).
- ❌ Not yet: actual Windows build (CI will do the first one), running
  the exe, sensor values on real hardware, CPU-temp PawnIO execution,
  AMD ADL, installer behaviour. **Do not claim the exe works until the
  CI build + a test on Mohamed's Windows machine happen.**

## Next steps

1. Push to GitHub; watch the first Actions run; fix CI issues.
2. Mohamed downloads the CI artifact installer, tests on his machine
   (Xeon W3680 + GTX 750 Ti): GPU temp/load + CPU load should be live;
   CPU temp `N/A` until step 3.
3. Implement PawnIO module execution (IntelMSR first — his CPU), decide
   the device-access model, verify hottest-core reading vs. LHM.
4. Pin PawnIO version + SHA256 in CI; vendor module licenses.
5. Polish: tray icon, scale setting, per-gauge show/hide, signed exe.
