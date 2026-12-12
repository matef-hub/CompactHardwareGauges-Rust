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

Download `CompactHardwareGauges-Setup.exe` from Releases and run it. It is
one file and needs no internet connection: the app and the driver used for
CPU temperature are both inside it.

Setup offers two install modes:

- **All users (administrator)** — the default, one Windows prompt. The
  "Install the PawnIO sensor driver" checkbox (ticked) installs the signed
  [PawnIO](https://github.com/namazso/PawnIO.Setup) kernel driver, which is
  what allows reading CPU temperature (Windows does not expose CPU
  temperature to normal programs).
- **Only for me (no administrator rights)** — the app installs under your
  own profile and the driver is skipped. Everything works except CPU
  temperature, which shows `N/A`.

Because the driver can only be opened by administrators, in an all-users
install the "Start with Windows" option registers a scheduled task that
launches the gauges elevated at logon — no UAC prompt each time you sign
in. In a per-user install it uses a plain Run entry instead. If you launch
the app manually without admin rights it still works; only CPU temperature
may show `N/A`. Everything else is read directly from Windows / your GPU
driver:

- CPU load — Win32 `GetSystemTimes`
- GPU load — Windows performance counters (PDH GPU Engine)
- GPU temperature — NVIDIA NVML from your graphics driver
  (AMD support planned)
- CPU temperature — PawnIO driver bundled in the installer
  (Intel package/core MSRs, AMD SMN Tctl)

## Build from source

```powershell
cargo build --release
```

Produces a single `CompactHardwareGauges.exe`. The full installer
(including the PawnIO driver) is built by GitHub Actions on a Windows
runner — see `.github/workflows/release.yml` and `PLAN.md`.

## Status

Early development. The UI, CPU load, GPU load, NVIDIA GPU
temperature, and CPU temperature via PawnIO are implemented, but the
CPU-temperature path (and the elevated autostart task) has not yet
been verified on real Windows hardware — that first test happens on
the target machine after a CI build. AMD GPU temperature support is
still planned. Unavailable readings always show `N/A`; values are
never faked. See `PLAN.md` for the architecture and the honest
verification status.

## License

MIT — see [LICENSE](LICENSE). The installer bundles third-party components:
the PawnIO driver (GPL-2.0) and its modules (LGPL-2.1). Their licenses and
links are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), and the texts
are installed with the app under `licenses`.
