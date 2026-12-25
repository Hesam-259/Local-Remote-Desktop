; Inno Setup script for Local Remote Desktop (LRD) 0.2.0.
; Compile with Inno Setup 6 (iscc packaging\windows\lrd.iss) after
;   cargo build --release --workspace
; No code signing certificate is available; the installer is unsigned.
; The application is per-user interactive: it installs shortcuts and files,
; and does NOT register a Windows service (Session 0 cannot capture the
; interactive desktop).

#define MyAppName "Local Remote Desktop"
#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif
#define MyAppPublisher "LRD project"
#define MyAppExeName "lrd-desktop.exe"

[Setup]
AppId={{6f8f2d9e-5c1a-4d0f-9a3e-7b2c4e1d8a10}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\LRD
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\out
OutputBaseFilename=LRD-Setup-{#MyAppVersion}
LicenseFile=..\..\LICENSE
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
WizardStyle=modern

[Files]
Source: "..\..\target\release\lrd-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\lrd.exe";         DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\lrdd.exe";        DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\crates\lrd-gui\assets\lrd.ico";  DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md";                      DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\USER_GUIDE.md";                  DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\INSTALLATION.md";                DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\TROUBLESHOOTING.md";             DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE";                       DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT";                   DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\THIRD_PARTY_LICENSES.md";       DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\crates\lrd-gui\fonts\OFL.txt"; DestDir: "{app}"; DestName: "OFL-Vazirmatn.txt"; Flags: ignoreversion

[Icons]
Name: "{group}\Local Remote Desktop"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Local Remote Desktop Host Agent"; Filename: "{app}\lrdd.exe"; Parameters: "run"
Name: "{group}\Uninstall Local Remote Desktop"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Local Remote Desktop"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon
Name: "{userstartup}\Local Remote Desktop"; Filename: "{app}\{#MyAppExeName}"; Parameters: "--start-minimized"; Tasks: startup

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"
Name: "startup"; Description: "Start Local Remote Desktop when I sign in (starts in the tray)"; GroupDescription: "Startup:"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Start Local Remote Desktop now"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Configuration in %APPDATA%\LRD is preserved by default so trust and identity
; survive uninstall. Delete it manually if desired.
