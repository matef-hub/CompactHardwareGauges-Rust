; Inno Setup script — one installer, everything included.
; Bundles the app exe, the official PawnIO driver installer and the signed
; PawnIO modules, all fetched by CI at build time from pinned releases and
; verified by SHA256 (see .github/workflows/release.yml). Nothing is
; downloaded while the user runs Setup: the installer is a single offline
; CompactHardwareGauges-Setup.exe.
;
; CPU temperature needs a kernel driver (PawnIO). It is offered as a task,
; ticked by default in an all-users (administrator) install. Unticked, or in
; a per-user install, the app still works and the CPU gauge shows N/A.
;
; Autostart: the PawnIO device is accessible to administrators only, so in
; an all-users install a plain HKCU Run entry would start the app
; non-elevated and CPU temperature would show N/A. There the "autostart"
; task registers a Windows scheduled task (logon trigger, highest
; privileges, running as the installing user): one admin prompt at install
; time, no UAC prompt at logon. In a per-user install (no administrator
; rights) it falls back to an HKCU Run entry, and CPU temperature is N/A
; until the driver is installed separately.

#define AppName "Compact Hardware Gauges"
#define AppVersion "0.1.2"
#define AppExe "CompactHardwareGauges.exe"
#define AutostartTaskName "CompactHardwareGauges"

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
; Administrator mode is the default (it is what makes CPU temperature
; work). The user may still choose a per-user install with no admin rights
; from the install-mode dialog, or with /CURRENTUSER.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=commandline dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\icon.ico
; Upgrades while the gauges are running: close the old copy first.
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "cpudriver"; Description: "Install the PawnIO sensor driver (reads CPU temperature; without it the CPU gauge shows N/A)"; GroupDescription: "CPU temperature:"; Check: IsAdminInstallMode
Name: "autostart"; Description: "Start with Windows"; GroupDescription: "Options:"
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Options:"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icon.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}\licenses"; DestName: "LICENSE-CompactHardwareGauges.txt"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\licenses\GPL-2.0-PawnIO.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
; PawnIO signed modules used for CPU temperature (vendored by CI, hash-checked).
Source: "..\vendor\pawnio\*.bin"; DestDir: "{app}\pawnio"; Flags: ignoreversion; Tasks: cpudriver
Source: "..\vendor\pawnio\COPYING"; DestDir: "{app}\licenses"; DestName: "COPYING-PawnIO.Modules-LGPL-2.1.txt"; Flags: ignoreversion; Tasks: cpudriver
; Official PawnIO driver installer (already inside this Setup.exe — no
; download at install time), extracted to temp and run silently.
Source: "..\vendor\pawnio\PawnIO_setup.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall; Tasks: cpudriver

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\icon.ico"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon

[Run]
; Install the PawnIO kernel driver silently (CPU temperature). Failure is
; non-fatal: the app still runs and shows N/A for CPU temperature.
Filename: "{tmp}\PawnIO_setup.exe"; Parameters: "-install -silent"; \
  StatusMsg: "Installing the CPU temperature driver (PawnIO)..."; \
  Flags: runhidden waituntilterminated; Tasks: cpudriver
// Launch via the elevated logon task in an admin install, NOT directly:
// a postinstall launch runs as the original (non-elevated) user and CPU
// temperature would show N/A until the next logon (first-test bug).
// Per-user installs (or autostart unticked) launch the exe directly.
Filename: "{sys}\schtasks.exe"; Parameters: "/run /tn ""{#AutostartTaskName}"""; \
  Description: "Launch {#AppName}"; \
  Flags: nowait postinstall skipifsilent runhidden; Check: CanLaunchViaTask
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; \
  Flags: nowait postinstall skipifsilent runasoriginaluser; Check: not CanLaunchViaTask

[UninstallRun]
; Leave the shared PawnIO driver installed (other tools may use it);
; it can be removed separately via its own uninstaller.
; The autostart task/entry is removed in CurUninstallStepChanged.

[Code]
function CanLaunchViaTask: Boolean;
begin
  Result := IsAdminInstallMode and WizardIsTaskSelected('autostart');
end;

// Escape a string for use inside a PowerShell single-quoted literal.
function PsQuote(const S: String): String;
begin
  Result := S;
  StringChangeEx(Result, '''', '''''', True);
  Result := '''' + Result + '''';
end;

// Register the elevated logon task for the installing user (all-users
// install only).
//
// PowerShell's Register-ScheduledTask is used instead of
// "schtasks /create" because schtasks has no switches for two settings
// that matter for an always-on gauge: its defaults would refuse to
// start on battery power and would kill the app after the default
// 72-hour execution time limit.
//
// {username} is the account running Setup. In the normal case (the
// user approves the UAC prompt for their own admin account) that is
// the user who will log on. If different admin credentials were
// entered at the UAC prompt, the task is registered for that admin
// account instead — a known limitation; the app can still be launched
// manually. CPU temperature additionally requires the account to be
// an administrator, since the PawnIO device is admin-only.
procedure CreateAutostartTask;
var
  UserName, ExePath, Command: String;
  ResultCode: Integer;
begin
  UserName := ExpandConstant('{username}');
  ExePath := ExpandConstant('{app}\{#AppExe}');
  Command :=
    '$a = New-ScheduledTaskAction -Execute ' + PsQuote(ExePath) + '; ' +
    '$t = New-ScheduledTaskTrigger -AtLogOn -User ' + PsQuote(UserName) + '; ' +
    '$p = New-ScheduledTaskPrincipal -UserId ' + PsQuote(UserName) +
      ' -LogonType Interactive -RunLevel Highest; ' +
    '$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries ' +
      '-DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds 0) ' +
      '-MultipleInstances IgnoreNew; ' +
    'Register-ScheduledTask -TaskName ' + PsQuote('{#AutostartTaskName}') +
      ' -Action $a -Trigger $t -Principal $p -Settings $s -Force ' +
      '-Description ' + PsQuote('{#AppName} desktop gauges (elevated for CPU temperature)') +
      ' | Out-Null';
  ResultCode := -1;
  if not Exec('powershell.exe',
       '-NoProfile -ExecutionPolicy Bypass -Command "' + Command + '"',
       '', SW_HIDE, ewWaitUntilTerminated, ResultCode) or (ResultCode <> 0) then
    Log('Failed to register autostart scheduled task, result code: ' +
      IntToStr(ResultCode));
end;

// Per-user install: no administrator rights, so no scheduled task. A
// plain HKCU Run entry starts the gauges at logon without any prompt;
// CPU temperature stays N/A (the PawnIO device is admin-only).
procedure CreateAutostartRunEntry;
var
  ExePath: String;
begin
  ExePath := ExpandConstant('{app}\{#AppExe}');
  RegWriteStringValue(HKEY_CURRENT_USER,
    'Software\Microsoft\Windows\CurrentVersion\Run', 'CompactHardwareGauges',
    '"' + ExePath + '"');
end;

procedure DeleteAutostart;
var
  ResultCode: Integer;
begin
  // Best effort: the task and the Run entry may not exist.
  Exec('schtasks.exe', '/delete /tn "{#AutostartTaskName}" /f',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  RegDeleteValue(HKEY_CURRENT_USER,
    'Software\Microsoft\Windows\CurrentVersion\Run', 'CompactHardwareGauges');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    // Clear anything left by a previous install (including the legacy
    // HKCU Run entry from before the scheduled-task autostart), then set
    // up fresh if the user kept the autostart option checked. Failure is
    // non-fatal: the app still runs when launched manually.
    DeleteAutostart;
    if WizardIsTaskSelected('autostart') then
    begin
      if IsAdminInstallMode then
        CreateAutostartTask
      else
        CreateAutostartRunEntry;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    DeleteAutostart;
end;
