; BrowserOps Console — Inno Setup installer (F6)
; Build from the repo root (or CI):
;   ISCC packaging\windows\browserops.iss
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
; The path itself carries no quote characters. Each usage site wraps it in an
; Inno quoted string and doubles the inner quotes ("") per Inno Setup rules,
; so the {#...} preprocessor expansion never injects unbalanced quotes into
; a section line (mismatched-quote parse errors abort compilation).
#define DataDirPath "%APPDATA%\BrowserOps"

[Setup]
AppId={{7E6C2B4A-9D1F-4E52-A0B8-1C5F30A9B6E2}
AppName={#AppName}
AppVersion=0.2.0
AppPublisher=BrowserOps
DefaultDirName={autopf}\BrowserOps
DefaultGroupName=BrowserOps
DisableProgramGroupPage=yes
; Relative to SourceDir (this script's dir): packaging\windows\..\..\dist
; resolves to the repo-root dist\ folder that CI uploads the installer from.
OutputDir=..\..\dist
OutputBaseFilename=BrowserOps-Setup-x64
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
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: "--data-dir ""{#DataDirPath}"""; Comment: "Launch BrowserOps Console (opens the UI automatically)"
Name: "{group}\{#AppName} (portable data dir)"; Filename: "{app}\{#AppExe}"; Parameters: "--no-open"; Comment: "Launch without opening the browser (uses .\data)"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: "--data-dir ""{#DataDirPath}"""; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "--data-dir ""{#DataDirPath}"""; Description: "Launch {#AppName} now"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; User data (%APPDATA%\BrowserOps) is intentionally left untouched so an
; upgrade/reinstall keeps profiles, recipes and the audit trail.
Type: files; Name: "{app}\*.log"
