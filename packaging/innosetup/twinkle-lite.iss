; Inno Setup 6 installer script for Twinkle Lite
; Built via scripts\package-release.ps1 or directly with ISCC.exe:
;   ISCC.exe /DAppVersion=1.0.0 packaging\innosetup\twinkle-lite.iss

#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif
#ifndef RepoRoot
  #define RepoRoot "..\.."
#endif
#ifndef SourceExe
  #define SourceExe RepoRoot + "\target\release\twinkle-lite.exe"
#endif
#ifndef OutputDir
  #define OutputDir RepoRoot + "\dist"
#endif

#define AppName "Twinkle Lite"
#define AppPublisher "Rofii"
#define AppURL "https://github.com/Rofii/Twinkle-Lite"
#define AppExeName "twinkle-lite.exe"

[Setup]
; Immutable AppId GUID — never change after v1.0.0 so upgrades overwrite in place.
AppId={{6C7AC7CC-0B32-46DA-808F-BBA11DFE75C9}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
LicenseFile={#RepoRoot}\LICENSE
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=TwinkleLite-Setup-{#AppVersion}-x64
SetupIconFile={#RepoRoot}\assets\twinkle.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes
CloseApplicationsFilter=*.exe
RestartApplications=yes
ChangesEnvironment=yes
VersionInfoVersion={#AppVersion}.0
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
VersionInfoCopyright=Copyright (c) 2026 {#AppPublisher}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Start {#AppName} with Windows"; GroupDescription: "Additional options:"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add {#AppName} to PATH (for CLI commands)"; GroupDescription: "Additional options:"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExeName}"; Flags: ignoreversion
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Parameters: "--Show"; Comment: "Control monitor brightness, contrast, and night mode"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Parameters: "--Show"; Tasks: desktopicon; Comment: "Control monitor brightness, contrast, and night mode"

[Registry]
; Register App Paths so Win+R -> "twinkle-lite" works without mutating PATH.
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#AppExeName}"; ValueType: string; ValueName: ""; ValueData: "{app}\{#AppExeName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#AppExeName}"; ValueType: string; ValueName: "Path"; ValueData: "{app}"
; The Run key is always in HKCU, shared with the app's own Start with Windows toggle.
; [Code] sets this task from the current value on upgrade and removes the value when unticked.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "TwinkleLite"; ValueData: """{app}\{#AppExeName}"" --minimized"; Tasks: autostart

[Run]
Filename: "{app}\{#AppExeName}"; Parameters: "--Show"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
const
  WM_CLOSE = $0010;
  HOST_WINDOW_CLASS = 'TwinkleLite.Host';
  RUN_KEY = 'Software\Microsoft\Windows\CurrentVersion\Run';
  { The on/off switch Windows shows in Settings > Apps > Startup and Task Manager. }
  STARTUP_APPROVED_KEY = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';
  RUN_VALUE = 'TwinkleLite';

var
  AutostartTaskSynced: Boolean;

{ True when the per-user startup entry runs the copy installed in Dir. A portable
  copy or another install elsewhere is not ours to change. }
function RunValueStartsAppIn(const Dir: string): Boolean;
var
  Command, Exe: string;
begin
  Result := False;
  if Dir = '' then
    Exit;
  if not RegQueryStringValue(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, Command) then
    Exit;
  Command := Lowercase(Trim(Command));
  if (Command <> '') and (Command[1] = '"') then
    Delete(Command, 1, 1);
  Exe := Lowercase(AddBackslash(Dir) + '{#AppExeName}');
  Result := Copy(Command, 1, Length(Exe)) = Exe;
end;

{ True when Windows has the startup entry switched off: an odd first byte. }
function StartupSwitchedOffInWindows: Boolean;
var
  Approval: AnsiString;
begin
  Result := RegQueryBinaryValue(HKEY_CURRENT_USER, STARTUP_APPROVED_KEY, RUN_VALUE, Approval) and
    (Length(Approval) > 0) and ((Ord(Approval[1]) and 1) = 1);
end;

{ True when the command line chooses the autostart task itself. }
function AutostartTaskSetByCommandLine: Boolean;
begin
  Result := (ExpandConstant('{param:TASKS|<none>}') <> '<none>') or
    (Pos('autostart', Lowercase(ExpandConstant('{param:MERGETASKS|}'))) > 0);
end;

{ On upgrade, use the current startup setting instead of the previous task choice,
  because the user may have changed it in the app since then. }
procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID <> wpSelectTasks) or AutostartTaskSynced then
    Exit;
  AutostartTaskSynced := True;
  if (WizardForm.PrevAppDir = '') or AutostartTaskSetByCommandLine then
    Exit;
  if RunValueStartsAppIn(WizardForm.PrevAppDir) and not StartupSwitchedOffInWindows then
    WizardSelectTasks('autostart')
  else
    WizardSelectTasks('!autostart');
end;

procedure CloseRunningTwinkleLite;
var
  HostWnd: HWND;
  Attempt: Integer;
begin
  HostWnd := FindWindowByClassName(HOST_WINDOW_CLASS);
  if HostWnd = 0 then
    Exit;

  PostMessage(HostWnd, WM_CLOSE, 0, 0);
  for Attempt := 1 to 40 do
  begin
    Sleep(100);
    if FindWindowByClassName(HOST_WINDOW_CLASS) = 0 then
      Exit;
  end;
end;

function NormalizePathSegment(const Segment: string): string;
begin
  Result := Trim(Segment);
  while (Length(Result) > 0) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
  Result := Lowercase(Result);
end;

procedure GetEnvRegistryLocation(var RootKey: Integer; var SubKey: string);
begin
  if IsAdminInstallMode then
  begin
    RootKey := HKEY_LOCAL_MACHINE;
    SubKey := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  end
  else
  begin
    RootKey := HKEY_CURRENT_USER;
    SubKey := 'Environment';
  end;
end;

function PathContainsDir(const PathValue, Dir: string): Boolean;
var
  Target, Remaining, Segment: string;
  SepPos: Integer;
begin
  Result := False;
  Target := NormalizePathSegment(Dir);
  if Target = '' then
    Exit;

  Remaining := PathValue;
  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos > 0 then
    begin
      Segment := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end
    else
    begin
      Segment := Remaining;
      Remaining := '';
    end;

    if NormalizePathSegment(Segment) = Target then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

procedure AddDirToPath(const Dir: string);
var
  RootKey: Integer;
  SubKey, CurrentPath, NewPath: string;
begin
  GetEnvRegistryLocation(RootKey, SubKey);
  if not RegQueryStringValue(RootKey, SubKey, 'Path', CurrentPath) then
    CurrentPath := '';

  if PathContainsDir(CurrentPath, Dir) then
    Exit;

  if (CurrentPath <> '') and (CurrentPath[Length(CurrentPath)] <> ';') then
    NewPath := CurrentPath + ';' + Dir
  else
    NewPath := CurrentPath + Dir;

  RegWriteExpandStringValue(RootKey, SubKey, 'Path', NewPath);
end;

procedure RemoveDirFromPath(const Dir: string);
var
  RootKey: Integer;
  SubKey, CurrentPath, Target, Remaining, Segment, Rebuilt: string;
  SepPos: Integer;
  Changed: Boolean;
begin
  GetEnvRegistryLocation(RootKey, SubKey);
  if not RegQueryStringValue(RootKey, SubKey, 'Path', CurrentPath) then
    Exit;

  Target := NormalizePathSegment(Dir);
  if Target = '' then
    Exit;

  Remaining := CurrentPath;
  Rebuilt := '';
  Changed := False;

  while Remaining <> '' do
  begin
    SepPos := Pos(';', Remaining);
    if SepPos > 0 then
    begin
      Segment := Copy(Remaining, 1, SepPos - 1);
      Delete(Remaining, 1, SepPos);
    end
    else
    begin
      Segment := Remaining;
      Remaining := '';
    end;

    if NormalizePathSegment(Segment) = Target then
    begin
      Changed := True;
    end
    else if Trim(Segment) <> '' then
    begin
      if Rebuilt <> '' then
        Rebuilt := Rebuilt + ';' + Segment
      else
        Rebuilt := Segment;
    end;
  end;

  if Changed then
    RegWriteExpandStringValue(RootKey, SubKey, 'Path', Rebuilt);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseRunningTwinkleLite;
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then
    Exit;
  if WizardIsTaskSelected('addtopath') then
    AddDirToPath(ExpandConstant('{app}'));
  if (not WizardIsTaskSelected('autostart')) and
    (RunValueStartsAppIn(ExpandConstant('{app}')) or
     RunValueStartsAppIn(WizardForm.PrevAppDir)) then
    RegDeleteValue(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
  { Switch the entry back on in Windows only when the user chose the task, not
    when a silent install selected it by default. }
  if WizardIsTaskSelected('autostart') and StartupSwitchedOffInWindows and
    ((not WizardSilent) or AutostartTaskSetByCommandLine) then
    RegDeleteValue(HKEY_CURRENT_USER, STARTUP_APPROVED_KEY, RUN_VALUE);
end;

function InitializeUninstall(): Boolean;
begin
  CloseRunningTwinkleLite;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { Remove our startup entry, but keep one that belongs to a portable copy. }
    if RunValueStartsAppIn(ExpandConstant('{app}')) then
      RegDeleteValue(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);

    RemoveDirFromPath(ExpandConstant('{app}'));

    { On interactive uninstall only, offer to remove saved user settings. }
    DataDir := ExpandConstant('{userappdata}\Twinkle Lite');
    if (not UninstallSilent) and DirExists(DataDir) then
    begin
      if MsgBox(
        'Do you also want to remove your saved Twinkle Lite settings (' + DataDir + ')?',
        mbConfirmation,
        MB_YESNO or MB_DEFBUTTON2
      ) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;
