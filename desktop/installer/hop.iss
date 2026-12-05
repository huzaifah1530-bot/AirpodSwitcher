; Hop for Windows installer (Inno Setup 6).
;   iscc /DAppVersion=1.1.0 installer\hop.iss      (from desktop/, after cargo build --release)
;
; Per-user install: no admin prompt, installs to %LOCALAPPDATA%\Programs\Hop
; (where VS Code, Discord and other per-user apps go), Start menu entry,
; uninstaller in Settings > Apps.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{8F3C2A52-5E3B-4D2B-9C7E-6A1F0B5D2E11}
AppName=Hop
AppVersion={#AppVersion}
AppVerName=Hop {#AppVersion}
AppPublisher=Hop
AppPublisherURL=https://github.com/huzaifah1530-bot/AirpodSwitcher
AppSupportURL=https://github.com/huzaifah1530-bot/AirpodSwitcher/issues
AppUpdatesURL=https://github.com/huzaifah1530-bot/AirpodSwitcher/releases
AppComments=Moves your AirPods between your iPhone and this PC.
VersionInfoVersion={#AppVersion}
VersionInfoDescription=Hop Setup
DefaultDirName={localappdata}\Programs\Hop
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\dist
OutputBaseFilename=Hop-Setup-{#AppVersion}
SetupIconFile=..\res\hop.ico
UninstallDisplayIcon={app}\Hop.exe
UninstallDisplayName=Hop
WizardStyle=modern
WizardSizePercent=100
Compression=lzma2/max
SolidCompression=yes
; Hop closes itself through PrepareToInstall below; the Restart Manager is a fallback.
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked

[Files]
Source: "..\target\release\Hop.exe"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Versions before 1.1 installed the listener under this name.
Type: files; Name: "{app}\hop-listener.exe"

[Icons]
Name: "{autoprograms}\Hop"; Filename: "{app}\Hop.exe"; Comment: "Move your AirPods between your iPhone and this PC"
Name: "{autodesktop}\Hop"; Filename: "{app}\Hop.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Hop.exe"; Description: "Open Hop"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Removes Start-with-Windows and closes Hop so its files can be deleted.
Filename: "{app}\Hop.exe"; Parameters: "--uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "HopUninstall"

[Code]
// Close a running Hop before files are replaced, including pre-1.1 copies
// that don't understand --quit.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  if FileExists(ExpandConstant('{app}\Hop.exe')) then
    Exec(ExpandConstant('{app}\Hop.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM hop-listener.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
