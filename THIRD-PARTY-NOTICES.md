# Third-party notices

Compact Hardware Gauges itself is MIT-licensed — see [LICENSE](LICENSE).

`CompactHardwareGauges-Setup.exe` bundles the components below. Both are
baked into the installer when CI builds it, from pinned upstream releases
whose SHA256 is checked before use (see
[`.github/workflows/release.yml`](.github/workflows/release.yml)); Setup
downloads nothing while it runs.

## PawnIO — kernel driver

- Bundled: `PawnIO_setup.exe`, the official signed PawnIO installer, run
  silently with `-install -silent` when the driver checkbox is ticked.
- Version: **2.2.0** (pinned in CI).
- Author: namazso.
- Source: <https://github.com/namazso/PawnIO>
- Release used: <https://github.com/namazso/PawnIO.Setup/releases/tag/2.2.0>
- Website: <https://pawnio.eu/>
- License: GPL-2.0 (<https://github.com/namazso/PawnIO/blob/master/COPYING>).
  The signed build is redistributed unmodified, exactly as published
  upstream. PawnIO is provided "as is", without warranty of any kind; use
  at your own risk.

## PawnIO.Modules — signed sensor modules

- Bundled: `IntelMSR.bin` and `AMDFamily17.bin`, installed to
  `{app}\pawnio` next to the app, plus their license text installed to
  `{app}\licenses`.
- Version: **0.2.12** (pinned in CI).
- Source: <https://github.com/namazso/PawnIO.Modules>
- Release used: <https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12>
- License: LGPL-2.1. The full text ships in the upstream release archive
  as `COPYING` and is installed with the app as
  `COPYING-PawnIO.Modules-LGPL-2.1.txt`.

## Why they are bundled

Windows does not expose CPU temperature to user-mode programs; reading the
CPU's thermal registers needs a kernel driver. PawnIO is that driver, and
the modules are the signed scripts that read the registers for Intel
(MSR) and AMD (SMN) CPUs. If the driver is not installed — the checkbox
was cleared, or Setup ran without administrator rights — the app still
works and the CPU gauge shows `N/A`.
