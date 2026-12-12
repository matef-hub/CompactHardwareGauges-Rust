; Inno Setup script — one installer, everything included.
; Bundles the app exe + the official PawnIO driver installer (downloaded
; at build time by CI from namazso/PawnIO.Setup releases and checksum-
; verified there). PawnIO is installed silently during setup so CPU
; temperature works with no extra steps for the user.
;
; Autostart: the PawnIO device is accessible to administrators only, so
; a plain HKCU Run entry would start the app non-elevated and CPU
; temperature would show N/A. Instead, the "autostart" task registers a
; Windows scheduled task (logon trigger, highest privileges, running as
; the installing user): one admin prompt at install time, no UAC prompt
; at logon. Launching the app manually without admin rights still
; works; only CPU temperature may show N/A then.

#define AppName "Compact Hardware Gauges"
#define AppVersion "0.1.0"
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
; Driver installation needs admin; one UAC prompt for the whole setup.
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
UninstallDisplayIcon={app}\{#AppExe}

[Tasks]
Name: "autostart"; Description: "Start with Windows (runs elevated so CPU temperature can be read)"; GroupDescription: "Options:"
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
; The autostart scheduled task is removed in CurUninstallStepChanged.

[Code]
// Escape a string for use inside a PowerShell single-quoted literal.
function PsQuote(const S: String): String;
begin
  Result := S;
  StringChangeEx(Result, '''', '''''', True);
  Result := '''' + Result + '''';
end;

// Register the elevated logon task for the installing user.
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

procedure DeleteAutostartTask;
var
  ResultCode: Integer;
begin
  // Best effort: the task may not exist (autostart was never enabled).
  Exec('schtasks.exe', '/delete /tn "{#AutostartTaskName}" /f',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    // Clear any task from a previous install (and the legacy HKCU Run
    // entry from before the scheduled-task autostart), then register
    // fresh if the user kept the autostart option checked. Failure is
    // non-fatal: the app still runs when launched manually.
    DeleteAutostartTask;
    RegDeleteValue(HKEY_CURRENT_USER,
      'Software\Microsoft\Windows\CurrentVersion\Run', 'CompactHardwareGauges');
    if WizardIsTaskSelected('autostart') then
      CreateAutostartTask;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    DeleteAutostartTask;
end;
