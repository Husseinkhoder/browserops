; BrowserOps Console — Inno Setup installer (F6)
; Build (from repo root): ISCC packaging\windows\browserops.iss /DBinaryPath=target\release
; Installed mode stores data in %APPDATA%\BrowserOps; portable mode (running the
; exe directly) keeps ./data beside the executable.

#ifndef BinaryPath
#define BinaryPath "..\..\target\release"
#endif

#define AppName "BrowserOps Console"
#define AppExe "browserops.exe"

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

[Files]
Source: "{#BinaryPath}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "Launch BrowserOps Console (opens the UI automatically)"
Name: "{group}\{#AppName} (no auto-open)"; Filename: "{app}\{#AppExe}"; Parameters: "--no-open"; Comment: "Launch without opening the browser"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop icon"; GroupDescription: "Additional icons:"; Flags: unchecked

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName} now"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Leave user data (%APPDATA%\BrowserOps) untouched on uninstall on purpose.
Type: files; Name: "{app}\*.log"
