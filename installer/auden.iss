; Auden installer. Build it with installer\build.ps1, which passes AppVersion, ExePath and CrtDir.
#ifndef AppVersion
  #error Run installer\build.ps1
#endif
; The app opens auden.db in its working directory unless told otherwise, so every shortcut names it.
#define DataDir "{localappdata}\Auden"
; The quotes are doubled twice: once for this line, once for the Parameters value below.
#define AppArgs "--db """"{localappdata}\Auden\auden.db"""""

[Setup]
; Never change AppId: an upgrade finds the installed copy by it.
AppId={{7C1B0E52-4B0F-4C0B-9C55-3E0D6A8F21B4}
AppName=Auden
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\Auden
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\target\installer
OutputBaseFilename=Auden-Setup-{#AppVersion}
SetupIconFile=..\assets\brand\icons\auden.ico
UninstallDisplayIcon={app}\auden-ui.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "hebrew"; MessagesFile: "compiler:Languages\Hebrew.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"

[Dirs]
; The books stay when the program is removed.
Name: "{#DataDir}"; Flags: uninsneveruninstall

[Files]
Source: "{#ExePath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#CrtDir}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Auden"; Filename: "{app}\auden-ui.exe"; Parameters: "{#AppArgs}"; WorkingDir: "{#DataDir}"
Name: "{autodesktop}\Auden"; Filename: "{app}\auden-ui.exe"; Parameters: "{#AppArgs}"; WorkingDir: "{#DataDir}"; Tasks: desktopicon

[Run]
Filename: "{app}\auden-ui.exe"; Parameters: "{#AppArgs}"; WorkingDir: "{#DataDir}"; Description: "{cm:LaunchProgram,Auden}"; Flags: nowait postinstall skipifsilent