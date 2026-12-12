; Inno Setup script — one installer, everything included.
; Bundles the app exe + the official PawnIO driver installer (downloaded
; at build time by CI from namazso/PawnIO.Setup releases and checksum-
; verified there). PawnIO is installed silently during setup so CPU
; temperature works with no extra steps for the user.

#define AppName "Compact Hardware Gauges"
#define AppVersion "0.1.0"
#define AppExe "CompactHardwareGauges.exe"

[Setup]
AppId={{8F3A2C41-6B7D-4E2A-9C15-3D5E7A1B4F60}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Mohamed Atef
DefaultDirName={autopf}\CompactHardwareGauges
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=CompactHardwareGauges-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; Driver installation needs admin; one UAC prompt for the whole setup.
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
UninstallDisplayIcon={app}\{#AppExe}

[Tasks]
Name: "autostart"; Description: "Start with Windows"; GroupDescription: "Options:"
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Options:"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
; PawnIO signed modules used for CPU temperature (vendored by CI).
Source: "..\vendor\pawnio\*.bin"; DestDir: "{app}\pawnio"; Flags: ignoreversion skipifsourcedoesntexist
; Official PawnIO driver installer, extracted to temp and run silently.
Source: "..\vendor\pawnio\PawnIO_setup.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Autostart for the installing user.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
  ValueType: string; ValueName: "CompactHardwareGauges"; \
  ValueData: """{app}\{#AppExe}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
; Install the PawnIO kernel driver silently (CPU temperature). Failure is
; non-fatal: the app still runs and shows N/A for CPU temperature.
Filename: "{tmp}\PawnIO_setup.exe"; Parameters: "-install -silent"; \
  StatusMsg: "Installing hardware sensor driver (PawnIO)..."; \
  Flags: runhidden waituntilterminated
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; \
  Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
; Leave the shared PawnIO driver installed (other tools may use it);
; it can be removed separately via its own uninstaller.
