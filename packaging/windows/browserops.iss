; BrowserOps Console — Inno Setup installer (F6)
; Build from the repo root (or CI):
;   ISCC packaging\windows\browserops.iss /DBinaryPath=target\release
;
; Data directory policy:
;   - installed mode: the Start Menu shortcuts launch the exe with
;     --data-dir "%APPDATA%\BrowserOps" so profile data survives upgrades.
;   - portable mode: running browserops.exe directly (no flag) keeps using
;     the .\data folder beside the executable. Both modes coexist without
;     clobbering each other.

#ifndef BinaryPath
#define BinaryPath "..\..\target\release"
#endif

#define AppName "BrowserOps Console"
#define AppExe "browserops.exe"
#define DataDirArgs '--data-dir "%APPDATA%\BrowserOps"'

[Setup]
AppId={{7E6C2B4A-9D1F-4E52-A0B8-1C5F30A9B6E2}
AppName={#AppName}
AppVersion=0.2.0
AppPublisher=BrowserOps
DefaultDirName={autopf}\BrowserOps
DefaultGroupName=BrowserOps
DisableProgramGroupPage=yes
OutputDir=dist
OutputBaseFilename=browserops-setup-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequiredOverridesAllowed=dialog
UninstallDisplayIcon={app}\{#AppExe}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop icon"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "{#BinaryPath}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: {#DataDirArgs}; Comment: "Launch BrowserOps Console (opens the UI automatically)"
Name: "{group}\{#AppName} (portable data dir)"; Filename: "{app}\{#AppExe}"; Parameters: "--no-open"; Comment: "Launch without opening the browser (uses .\data)"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: {#DataDirArgs}; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Parameters: {#DataDirArgs}; Description: "Launch {#AppName} now"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; User data (%APPDATA%\BrowserOps) is intentionally left untouched so an
; upgrade/reinstall keeps profiles, recipes and the audit trail.
Type: files; Name: "{app}\*.log"
