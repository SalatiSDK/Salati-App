; Salati per-user installer, built by the installer build script:
;   ISCC /DAppVersion=X.Y.Z /DStageDir=<exe + third-party> /DOutputDir=<dir> Salati.iss
; No administrator rights. Default folder %LOCALAPPDATA%\Programs\Salati; the user may
; choose any folder they can write to. Upgrades reuse it.
; Not code-signed yet: Windows SmartScreen may warn on first run.

#ifndef AppVersion
  #error AppVersion is required
#endif
#ifndef StageDir
  #error StageDir is required
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
; Never change: Windows uses it to find the installed copy for upgrades.
#define AppGuid "134D6A1F-7CD9-40FE-9072-BF71B078F014"
; Must match product::INSTANCE_KEY for release builds.
#define AppMutexName "Local\SLT4.Salati.desktop-v1"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define RunValue "SLT4.Salati"
#define SettingsDir "{localappdata}\SLT4\Salati"

[Setup]
AppId={{{#AppGuid}}
AppName={cm:AppName}
AppVersion={#AppVersion}
AppVerName={cm:AppName} {#AppVersion}
AppPublisher=Salati SDK
AppPublisherURL=https://salatikw.com
AppSupportURL=https://salatikw.com
AppUpdatesURL=https://salatikw.com/updates/
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName=Salati
VersionInfoDescription=Salati Setup
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Salati
; Folder page on a fresh install only; upgrades reuse the previous folder.
DisableDirPage=auto
UsePreviousAppDir=yes
DisableProgramGroupPage=yes
DisableWelcomePage=yes
DisableReadyPage=yes
UsePreviousTasks=yes
UninstallDisplayName={cm:AppName}
UninstallDisplayIcon={app}\salati.ico
SetupIconFile=..\..\..\assets\brand\logo.ico
OutputDir={#OutputDir}
OutputBaseFilename=Salati-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 version 1809 (build 17763, LTSC 2019) or later, and Windows 11.
; The binary itself loads from build 14393 (SystemParametersInfoForDpi in
; Slint); 17763 is the oldest Windows 10 edition still serviced.
MinVersion=10.0.17763
ShowLanguageDialog=auto
LanguageDetectionMethod=uilanguage
; Fallback when --quit-running could not close an older copy.
CloseApplications=force
RestartApplications=no

[Languages]
Name: "arabic"; MessagesFile: "compiler:Default.isl,Arabic.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
english.AppName=Salati
english.DesktopIcon=Create a desktop shortcut
english.StartWithWindows=Start Salati with Windows (hidden in the notification area)
english.LaunchSalati=Open Salati
english.FolderNotWritable=Salati cannot be installed in this folder because it needs administrator rights:%n%n%1%n%nChoose a folder in your account or on another drive, for example:%n%n%2
english.PrivacyNote=Salati sends no personal data. It only asks github.com for new versions, and you can turn this off in Settings.
english.PrivacyLink=Privacy policy: salatikw.com/privacy
english.RemoveSettings=Also delete your Salati settings?%n%nChoose No to keep them for a later install.

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; Flags: unchecked; Check: IsFreshInstall
Name: "startup"; Description: "{cm:StartWithWindows}"; Check: IsFreshInstall

[InstallDelete]
; One shortcut name per language; remove both before creating the current one.
Type: files; Name: "{userprograms}\Salati.lnk"
Type: files; Name: "{userprograms}\صلاتي.lnk"

[Files]
Source: "{#StageDir}\salati.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\third-party\*"; DestDir: "{app}\third-party"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\..\assets\brand\logo.ico"; DestDir: "{app}"; DestName: "salati.ico"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{cm:AppName}"; Filename: "{app}\salati.exe"; IconFilename: "{app}\salati.ico"
Name: "{userdesktop}\{cm:AppName}"; Filename: "{app}\salati.exe"; IconFilename: "{app}\salati.ico"; Tasks: desktopicon

[Registry]
; The same value Salati writes from Settings, so the app shows it as on.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "{#RunValue}"; ValueData: """{app}\salati.exe"" --start-hidden"; Tasks: startup

[Run]
Filename: "{app}\salati.exe"; Description: "{cm:LaunchSalati}"; Flags: nowait postinstall skipifsilent
; In-app update: Salati exits, this silent upgrade runs, then Salati starts again.
Filename: "{app}\salati.exe"; Flags: nowait; Check: RelaunchRequested

[UninstallDelete]
Type: files; Name: "{userdesktop}\Salati.lnk"
Type: files; Name: "{userdesktop}\صلاتي.lnk"

[Code]
var
  Upgrading: Boolean;

function IsFreshInstall: Boolean;
begin
  Result := not Upgrading;
end;

function RelaunchRequested: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

procedure WaitForSalatiToExit(Milliseconds: Integer);
var
  Waited: Integer;
begin
  Waited := 0;
  while CheckForMutexes('{#AppMutexName}') and (Waited < Milliseconds) do
  begin
    Sleep(200);
    Waited := Waited + 200;
  end;
end;

procedure AskSalatiToExit;
var
  Code: Integer;
  Exe: String;
begin
  Exe := ExpandConstant('{app}\salati.exe');
  if CheckForMutexes('{#AppMutexName}') and FileExists(Exe) then
    Exec(Exe, '--quit-running', '', SW_HIDE, ewWaitUntilTerminated, Code);
  WaitForSalatiToExit(15000);
end;

procedure OpenPrivacyPolicy(Sender: TObject);
var
  Code: Integer;
begin
  ShellExec('open', 'https://salatikw.com/privacy', '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

{ The privacy note under the task list: every fresh install shows this page. }
procedure InitializeWizard;
var
  Note, Link: TNewStaticText;
  Page: TWizardPage;
begin
  Page := PageFromID(wpSelectTasks);
  WizardForm.TasksList.Height := WizardForm.TasksList.Height - ScaleY(56);
  Note := TNewStaticText.Create(Page);
  Note.Parent := Page.Surface;
  Note.AutoSize := False;
  Note.WordWrap := True;
  Note.Left := 0;
  Note.Width := Page.SurfaceWidth;
  Note.Height := ScaleY(30);
  Note.Top := WizardForm.TasksList.Top + WizardForm.TasksList.Height + ScaleY(6);
  Note.Caption := CustomMessage('PrivacyNote');
  Link := TNewStaticText.Create(Page);
  Link.Parent := Page.Surface;
  Link.AutoSize := False;
  Link.Left := 0;
  Link.Width := Page.SurfaceWidth;
  Link.Height := ScaleY(16);
  Link.Top := Note.Top + Note.Height + ScaleY(2);
  Link.Caption := CustomMessage('PrivacyLink');
  Link.Font.Color := clBlue;
  Link.Font.Style := [fsUnderline];
  Link.Cursor := crHand;
  Link.OnClick := @OpenPrivacyPolicy;
end;

function InitializeSetup: Boolean;
begin
  Upgrading := RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1');
  Result := True;
end;

{ Per-user installer: refuse folders this account cannot write to (for example
  Program Files) with a clear message, instead of failing while copying files. }
function CanWriteTo(Dir: String): Boolean;
var
  Probe, Missing: String;
begin
  Missing := '';
  Probe := Dir;
  while (Probe <> '') and not DirExists(Probe) do
  begin
    Missing := Probe;
    Probe := ExtractFileDir(Probe);
    if Probe = Missing then Probe := '';
  end;
  Result := False;
  if Probe = '' then Exit;
  { Test inside the first missing folder: C:\ lets users create folders but
    not files. The test folder is removed again. }
  if Missing <> '' then
  begin
    if not CreateDir(Missing) then Exit;
    Probe := Missing;
  end;
  Result := SaveStringToFile(AddBackslash(Probe) + '.salati-write-test', 'ok', False);
  DeleteFile(AddBackslash(Probe) + '.salati-write-test');
  if Missing <> '' then RemoveDir(Missing);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID = wpSelectDir) and not CanWriteTo(WizardDirValue) then
  begin
    { No line may start with "[": Inno reads that as a section header. }
    { Suppressible, so a silent install with /SUPPRESSMSGBOXES fails at once. }
    SuppressibleMsgBox(FmtMessage(CustomMessage('FolderNotWritable'), [WizardDirValue,
      ExpandConstant('{localappdata}\Programs\Salati')]), mbError, MB_OK, IDOK);
    Result := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  AskSalatiToExit;
  Result := '';
end;

function InitializeUninstall: Boolean;
begin
  AskSalatiToExit;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Value: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    { Remove start-with-Windows only when it points at this installation. }
    if RegQueryStringValue(HKCU, '{#RunKey}', '{#RunValue}', Value) and
       (Pos(Lowercase(ExpandConstant('{app}\salati.exe')), Lowercase(Value)) > 0) then
      RegDeleteValue(HKCU, '{#RunKey}', '{#RunValue}');
  end;
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent and
     DirExists(ExpandConstant('{#SettingsDir}')) then
  begin
    if MsgBox(CustomMessage('RemoveSettings'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{#SettingsDir}'), True, True, True);
  end;
end;
