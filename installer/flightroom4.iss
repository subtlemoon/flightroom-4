; Flightroom 4.0 preview: its own install, next to 3.x. A different app id,
; folder and shortcuts, so installing or removing it never touches 3.x, and it
; never updates by itself (4.0 is opt-in).
#define Version GetEnv("FR4_VERSION")

[Setup]
AppId={{6F1C9C3E-4D0B-4E43-9B6A-F4A0E1E40040}
AppName=Flightroom 4.0 preview
AppVersion={#Version}
AppPublisher=Flightroom
DefaultDirName={localappdata}\Programs\Flightroom 4 Preview
DefaultGroupName=Flightroom 4.0 preview
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\out
OutputBaseFilename=Flightroom-4.0-preview-Setup-{#Version}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\flightroom4.exe
UninstallDisplayName=Flightroom 4.0 preview
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Tasks]
Name: "desktopicon"; Description: "Put a shortcut on the desktop"; Flags: unchecked

[Files]
Source: "..\target\release\flightroom4.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Flightroom 4.0 preview"; Filename: "{app}\flightroom4.exe"; AppUserModelID: "Jaewon.Flightroom4"
Name: "{userdesktop}\Flightroom 4.0 preview"; Filename: "{app}\flightroom4.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\flightroom4.exe"; Description: "Open Flightroom 4.0 preview"; Flags: nowait postinstall skipifsilent
