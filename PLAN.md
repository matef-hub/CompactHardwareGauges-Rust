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
  `IntelMSR.bin` / `AMDFamily17.bin` modules into `{app}\pawnio`.
  ✅ App-side module execution is now implemented in
  `src/sensors/cpu_temp.rs` from the documented PawnIO IOCTL protocol
  (device `\\?\GLOBALROOT\Device\PawnIO`, load-module IOCTL
  `0xA1B22084`, execute IOCTL `0xA1B22104` with a 32-byte function name
  + u64 args): vendor detected via CPUID; Intel reads TjMax
  (`MSR 0x1A2` bits 23:16, fallback 100 °C) minus the digital readout
  from package therm status (`0x1B1`, valid bit 31; per-core `0x19C`
  fallback) — a path valid since Nehalem, so it covers the Xeon W3680;
  AMD reads SMN Tctl (`0x59800`, bits 31:21 × 0.125 °C, −49 °C when
  range-select bit 19 is set; early Ryzen X/Threadripper Tctl reporting
  offsets are deliberately not guessed). Any failure — driver missing,
  not elevated, module absent, implausible value — yields `N/A` with
  backoff retry. Readings are never faked.
  ⚠️ **Implemented but not yet verified on real Windows hardware** —
  the first real test is on Mohamed's machine after a CI build.
  - Device access: the PawnIO device is admin-only. Decided model:
    the installer's autostart option registers a **scheduled task**
    (logon trigger, highest privileges, installing user) instead of an
    HKCU Run entry — one admin prompt at install, no UAC at logon.
    Launching manually without admin still works; CPU temperature may
    show `N/A`. Known limitation: if different admin credentials were
    entered at the install UAC prompt, the task is registered for that
    admin account (`{username}`), and CPU temperature requires the
    logon account to be an administrator. The app also best-effort
    starts the PawnIO service if it is demand-start and not running.
- **Config**: window position + always-on-top in
  `%APPDATA%\CompactHardwareGauges\config.txt`.
- **Installer**: Inno Setup (`installer/CompactHardwareGauges.iss`) —
  app + PawnIO modules + silent driver install + optional autostart
  via an elevated logon scheduled task (registered with PowerShell
  `Register-ScheduledTask`, because `schtasks /create` defaults would
  not start on battery and would kill the app after 72 hours; removed
  on uninstall). One admin prompt at install time; driver or task
  failure is non-fatal.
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
  the exe, sensor values on real hardware (including the now-
  implemented PawnIO CPU-temperature path and the scheduled-task
  autostart), AMD ADL, installer behaviour. **Do not claim the exe
  works until the CI build + a test on Mohamed's Windows machine
  happen.**

## Next steps

1. Push to GitHub; watch the first Actions run; fix CI issues.
2. Mohamed downloads the CI artifact installer, tests on his machine
   (Xeon W3680 + GTX 750 Ti): GPU temp/load + CPU load should be live;
   CPU temp should now also be live if the PawnIO path works as
   implemented — verify it against LibreHardwareMonitor, and check the
   elevated logon task starts the gauges after a reboot with no UAC
   prompt.
3. Pin PawnIO version + SHA256 in CI; vendor module licenses.
4. Polish: tray icon, scale setting, per-gauge show/hide, signed exe.
