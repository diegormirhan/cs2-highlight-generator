; Inno Setup 6 script. Per-user install (no admin): the bundled HLAE folder must stay writable (ffmpeg.ini).
; build.ps1 passes the version, from src-tauri\Cargo.toml.
#ifndef Version
  #define Version "0.0.0"
#endif
; The settings of DemoTools2 without the skins of who built the app.
#define Cfg "tools\demotools2\DemoTools2.default.cfg"
[Setup]
; Paths below start at the project folder.
SourceDir=..
; Same id and folder as version 1 (Python), so installing this one replaces it.
AppId=CS2 Highlight Generator
AppName=CS2 Highlights
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\CS2HighlightGenerator
DefaultGroupName=CS2 Highlights
PrivilegesRequired=lowest
OutputDir=dist
OutputBaseFilename=CS2Highlights-Setup
Compression=lzma2
SolidCompression=yes
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\CS2 Highlights.exe

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "pt"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[InstallDelete]
Type: files; Name: "{app}\LICENCAS.txt"
Type: filesandordirs; Name: "{app}\_internal"
Type: files; Name: "{app}\CS2HighlightGenerator.exe"
Type: files; Name: "{userdesktop}\CS2 Highlight Generator.lnk"
Type: filesandordirs; Name: "{userprograms}\CS2 Highlight Generator"

[Files]
Source: "dist\CS2 Highlights\*"; DestDir: "{app}"; Excludes: "DemoTools2*.cfg,*.log,ffmpeg.ini"; Flags: recursesubdirs ignoreversion
Source: "{#Cfg}"; DestDir: "{app}\tools\demotools2"; DestName: "DemoTools2.cfg"; Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{group}\CS2 Highlights"; Filename: "{app}\CS2 Highlights.exe"
Name: "{userdesktop}\CS2 Highlights"; Filename: "{app}\CS2 Highlights.exe"; Tasks: desktopicon

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"

[Run]
Filename: "{app}\CS2 Highlights.exe"; Description: "{cm:LaunchProgram,CS2 Highlights}"; Flags: nowait postinstall skipifsilent
; An update (update.rs) opens the app again by itself.
Filename: "{app}\CS2 Highlights.exe"; Flags: nowait skipifnotsilent
