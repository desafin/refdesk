; Inno Setup 6 script of the Windows installer refdesk-<version>-x86_64-windows-setup.exe
; (docs/ARCHITECTURE.md §9, docs/SPEC.md PORT-2). scripts/package-windows.ps1 compiles it:
;
;   ISCC.exe /DAppVersion=0.5.0 /DStageDir=<folder with refdesk.exe ...> /DOutputDir=dist refdesk.iss
;
; A per-user install without administrator rights (%LOCALAPPDATA%\Programs\refdesk). Everything it
; writes to the registry is under HKEY_CURRENT_USER: the Start menu shortcuts, the uninstall entry,
; and refdesk in the "Open with" list of .pdf, .md and .markdown files. It never makes refdesk the
; default app; Windows leaves that choice to the user (Settings > Apps > Default apps). Uninstalling
; removes the program files, the shortcuts and these registry entries; the user's data
; (%APPDATA%\refdesk, %LOCALAPPDATA%\refdesk with the translation models) stays.
; Not signed (PORT-12). Saved as UTF-8 with a BOM: Inno Setup reads it so for the Korean texts.

#ifndef AppVersion
  #error Pass the version: /DAppVersion=x.y.z
#endif
#ifndef StageDir
  #error Pass the folder with the files to install: /DStageDir=...
#endif
; Korean.isl comes with Inno Setup 6's installer (Languages\); stop rather than build an
; English-only installer.
#if !FileExists(AddBackslash(CompilerPath) + "Languages\Korean.isl")
  #error Languages\Korean.isl is missing from Inno Setup
#endif
#ifndef OutputDir
  #define OutputDir "Output"
#endif

; The same as APP_USER_MODEL_ID in crates/app/src/platform/mod.rs (a test there compares them):
; the Start menu shortcut and the running windows are one taskbar button.
#define AppUserModelID "desafin.refdesk"
; Its own ID for the Start menu shortcut that opens the model download: "All apps" shows one
; entry per ID, so with the same ID as refdesk it was not listed (checked in the VM, WP-107).
; The window it opens still joins refdesk's taskbar button: the process sets AppUserModelID.
#define InstallModelUserModelID "desafin.refdesk.installmodel"
#define AppExe "refdesk.exe"
#define PdfProgId "refdesk.pdf"
#define MarkdownProgId "refdesk.markdown"

[Setup]
; Never change AppId: it identifies the installation for updates and the uninstall entry
; (HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{AppId}_is1).
AppId={{0D719C2E-3DD2-466F-B7FC-28C0AB055060}
AppName=refdesk
AppVersion={#AppVersion}
AppVerName=refdesk {#AppVersion}
AppPublisher=refdesk project
AppPublisherURL=https://github.com/desafin/refdesk
AppSupportURL=https://github.com/desafin/refdesk/issues
AppUpdatesURL=https://github.com/desafin/refdesk/releases
VersionInfoVersion={#AppVersion}
VersionInfoProductName=refdesk
VersionInfoDescription=refdesk setup
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; {autopf} is %LOCALAPPDATA%\Programs for a per-user install.
DefaultDirName={autopf}\refdesk
DefaultGroupName=refdesk
DisableProgramGroupPage=yes
UninstallDisplayName=refdesk
UninstallDisplayIcon={app}\{#AppExe}
SetupIconFile=..\..\assets\refdesk.ico
OutputDir={#OutputDir}
OutputBaseFilename=refdesk-{#AppVersion}-x86_64-windows-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; A running refdesk holds refdesk.exe and the runtime DLLs: Setup closes it through the Restart
; Manager (asking first unless /SUPPRESSMSGBOXES) and does not start it again. "force": refdesk
; (winit) does not quit when the Restart Manager asks it to, so it is ended. Its session is saved
; two seconds after each change, so at most that much is lost. The uninstaller has no Restart
; Manager support: InitializeUninstall in [Code] ends a refdesk started from {app}.
CloseApplications=force
RestartApplications=no
; Tells Explorer that the "Open with" entries changed.
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"

[CustomMessages]
english.InstallModel=Install the translation model
korean.InstallModel=번역 모델 설치
english.InstallModelComment=Open refdesk to download the model of its built-in translation engine (about 2.5 GB)
korean.InstallModelComment=refdesk 를 열어 내장 번역 엔진의 모델을 받는다(약 2.5GB)
english.DownloadModel=Download the translation model (about 2.5 GB, needs the internet)
korean.DownloadModel=번역 모델 받기 (약 2.5GB, 인터넷 필요)
english.AppComment=Read and compare technical PDF and Markdown documents
korean.AppComment=기술 PDF·Markdown 문서를 나란히 읽고 비교한다
english.PdfType=PDF document
korean.PdfType=PDF 문서
english.CloseRunning=refdesk is running. It will be closed so that it can be removed.
korean.CloseRunning=refdesk 가 실행 중입니다. 제거하려면 닫아야 합니다.
english.MarkdownType=Markdown document
korean.MarkdownType=Markdown 문서

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[InstallDelete]
; Earlier versions had a PowerShell script for the model; refdesk downloads it itself now
; (refdesk --install-model, WP-107).
Type: files; Name: "{app}\install-model.ps1"

[Icons]
Name: "{group}\refdesk"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Comment: "{cm:AppComment}"; AppUserModelID: "{#AppUserModelID}"
; refdesk's own dialog that downloads the model (in the running refdesk if there is one).
Name: "{group}\{cm:InstallModel}"; Filename: "{app}\{#AppExe}"; Parameters: "--install-model"; WorkingDir: "{app}"; Comment: "{cm:InstallModelComment}"; AppUserModelID: "{#InstallModelUserModelID}"
Name: "{autodesktop}\refdesk"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Comment: "{cm:AppComment}"; AppUserModelID: "{#AppUserModelID}"; Tasks: desktopicon

[Registry]
; ProgIDs that "Open with" and Default apps show for refdesk.
Root: HKCU; Subkey: "Software\Classes\{#PdfProgId}"; ValueType: string; ValueName: ""; ValueData: "{cm:PdfType}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#PdfProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\Classes\{#PdfProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\{#MarkdownProgId}"; ValueType: string; ValueName: ""; ValueData: "{cm:MarkdownType}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#MarkdownProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\Classes\{#MarkdownProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
; "Open with" lists. Only a value of our own is added (an empty string: Inno's ValueType none
; writes no value); the default (the user's choice) is not touched. The keys are removed on
; uninstall only when nothing else is left in them (the uninstaller goes through these lines
; from the bottom up).
Root: HKCU; Subkey: "Software\Classes\.pdf"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "{#PdfProgId}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.md"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "{#MarkdownProgId}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.markdown"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.markdown\OpenWithProgids"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.markdown\OpenWithProgids"; ValueType: string; ValueName: "{#MarkdownProgId}"; ValueData: ""; Flags: uninsdeletevalue
; The application itself, for "Open with > Choose another app".
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "refdesk"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".md"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".markdown"; ValueData: ""
; Capabilities: refdesk appears in Settings > Apps > Default apps, where the user can choose it.
Root: HKCU; Subkey: "Software\refdesk"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\refdesk\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "refdesk"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\refdesk\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "{cm:AppComment}"
Root: HKCU; Subkey: "Software\refdesk\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\refdesk\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "{#PdfProgId}"
Root: HKCU; Subkey: "Software\refdesk\Capabilities\FileAssociations"; ValueType: string; ValueName: ".md"; ValueData: "{#MarkdownProgId}"
Root: HKCU; Subkey: "Software\refdesk\Capabilities\FileAssociations"; ValueType: string; ValueName: ".markdown"; ValueData: "{#MarkdownProgId}"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "refdesk"; ValueData: "Software\refdesk\Capabilities"; Flags: uninsdeletevalue
; "refdesk" in the Run dialog (Win+R) and `start refdesk`.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#AppExe}"; ValueType: string; ValueName: ""; ValueData: "{app}\{#AppExe}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,refdesk}"; Flags: nowait postinstall skipifsilent
; Off unless chosen, and not offered when a model is there already (NoModelYet). With both
; chosen only this one runs (NextButtonClick): it opens refdesk with the dialog.
Filename: "{app}\{#AppExe}"; Parameters: "--install-model"; Description: "{cm:DownloadModel}"; Flags: nowait postinstall skipifsilent unchecked; Check: NoModelYet

[Code]
// Whether refdesk's models folder has no model file (*.gguf) yet. File names are not written
// here: the list of models is in refdesk (docs/ARCHITECTURE.md §4.19).
function NoModelYet(): Boolean;
var
  FindRec: TFindRec;
begin
  Result := True;
  if FindFirst(ExpandConstant('{localappdata}\refdesk\models\*.gguf'), FindRec) then
  begin
    Result := False;
    FindClose(FindRec);
  end;
end;

// With both "Launch refdesk" and "Download the translation model" chosen on the last page, only
// the download runs: refdesk --install-model opens refdesk itself, with the dialog. Two refdesk
// started at the same moment can both miss the other's single-instance pipe and open two
// windows. Inno Setup runs the checked entries after this.
function NextButtonClick(CurPageID: Integer): Boolean;
var
  I, Launch, Download: Integer;
  Caption: String;
begin
  Result := True;
  if CurPageID <> wpFinished then
    Exit;
  Launch := -1;
  Download := -1;
  for I := 0 to WizardForm.RunList.Items.Count - 1 do
  begin
    Caption := WizardForm.RunList.ItemCaption[I];
    if Caption = CustomMessage('DownloadModel') then
      Download := I
    else if Caption = FmtMessage(CustomMessage('LaunchProgram'), ['refdesk']) then
      Launch := I;
  end;
  if (Launch >= 0) and (Download >= 0) then
    if WizardForm.RunList.Checked[Launch] and WizardForm.RunList.Checked[Download] then
      WizardForm.RunList.Checked[Launch] := False;
end;

// Runs PowerShell on the refdesk processes started from this installation's refdesk.exe ($p) and
// returns its exit code.
function OnRunningRefdesk(Action: String): Integer;
var
  Exe, Command: String;
  ResultCode: Integer;
begin
  Exe := ExpandConstant('{app}\{#AppExe}');
  StringChangeEx(Exe, '''', '''''', True);
  Command := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "' +
    '$p = @(Get-Process refdesk -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq ''' + Exe + ''' }); ' +
    Action + '"';
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'), Command, '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode) then
    ResultCode := -1;
  Result := ResultCode;
end;

// The uninstaller cannot remove files of a running refdesk: end it first (asking unless
// /SUPPRESSMSGBOXES; Cancel stops the uninstall).
function InitializeUninstall(): Boolean;
begin
  Result := True;
  if OnRunningRefdesk('exit [int]($p.Count -gt 0)') = 1 then
  begin
    if SuppressibleMsgBox(CustomMessage('CloseRunning'), mbInformation, MB_OKCANCEL, IDOK) = IDOK then
      OnRunningRefdesk('$p | Stop-Process -Force; $p | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue')
    else
      Result := False;
  end;
end;
