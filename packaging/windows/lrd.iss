; Inno Setup script for Local Remote Desktop (LRD).
; UNTESTED in 0.1.0. Compile with Inno Setup 6 after
;   cargo build --release --workspace
; and copy lrd.exe / lrdd.exe next to this script or adjust SourceDir.
; No code signing certificate is available; the installer is unsigned.

#define MyAppName "Local Remote Desktop"
#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#define MyAppPublisher "LRD project"
#define MyAppExeName "lrdd.exe"

[Setup]
AppId={{6f8f2d9e-5c1a-4d0f-9a3e-7b2c4e1d8a10}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\LRD
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=out
OutputBaseFilename=LRD-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayName={#MyAppName}

[Files]
Source: "..\..\target\release\lrd.exe";  DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\lrdd.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md";               DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\USER_GUIDE.md";           DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\INSTALLATION.md";         DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Local Remote Desktop Agent"; Filename: "{app}\{#MyAppExeName}"; Parameters: ""
Name: "{group}\Uninstall Local Remote Desktop"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Start the host agent now"; Flags: postinstall skipifsilent

[UninstallDelete]
; Configuration in %APPDATA%\LRD is preserved by default so trust and identity
; survive uninstall. Delete it manually if desired.
