# Compact Hardware Gauges — Rust edition

Two compact desktop gauges for CPU and GPU temperature and load on
Windows — a standalone Rust rewrite of the
[Rainmeter original](https://github.com/matef-hub/CompactHardwareGauges).

**Install and it just works.** One installer, no Rainmeter, no
LibreHardwareMonitor, no web server, no plugin, no sensor-name editing.
Hardware is auto-detected.

![status](https://img.shields.io/badge/status-early%20development-orange)

## What the gauges show

| Gauge | Temperature | Load | Colour |
| --- | --- | --- | --- |
| CPU | Hottest core / package | Total CPU load | Cyan |
| GPU | GPU core | 3D engine load | Green |

Outer arc + needle = temperature (20–100 °C dial), lower arc = load.
Accent turns amber then red at CPU 70/85 °C, GPU 75/88 °C. Refreshes
every 3 seconds; unavailable readings show `N/A`. Drag to move,
right-click for options (always-on-top, exit). Position is remembered.

## Install

Download `CompactHardwareGauges-Setup.exe` from Releases and run it.
Approve the single Windows admin prompt — the installer also installs
the signed [PawnIO](https://github.com/namazso/PawnIO.Setup) kernel
driver silently, which is what allows reading CPU temperature (Windows
does not expose CPU temperature to normal programs). Everything else is
read directly from Windows / your GPU driver:

- CPU load — Win32 `GetSystemTimes`
- GPU load — Windows performance counters (PDH GPU Engine)
- GPU temperature — NVIDIA NVML from your graphics driver
  (AMD support planned)
- CPU temperature — PawnIO driver bundled in the installer

## Build from source

```powershell
cargo build --release
```

Produces a single `CompactHardwareGauges.exe`. The full installer
(including the PawnIO driver) is built by GitHub Actions on a Windows
runner — see `.github/workflows/release.yml` and `PLAN.md`.

## Status

Early development. The UI, CPU load, GPU load, and NVIDIA GPU
temperature are implemented; CPU temperature via PawnIO and AMD GPU
support are in progress. See `PLAN.md` for the architecture and the
honest verification status.

## License

MIT. PawnIO is a separate project by namazso, bundled under its own
license terms.
