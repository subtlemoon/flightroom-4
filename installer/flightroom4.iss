; Flightroom 4.0: its own install, next to 3.x. A different app id, folder and
; shortcuts, so installing or removing it never touches 3.x. 3.x never installs
; it (4.0 is opt-in); once installed, 4.0 updates itself from its own channel
; by running this installer with /VERYSILENT (and /relaunch=1 for "Restart now").
#define Version GetEnv("FR4_VERSION")

[Setup]
AppId={{6F1C9C3E-4D0B-4E43-9B6A-F4A0E1E40040}
AppName=Flightroom 4.0
AppVersion={#Version}
AppPublisher=Flightroom
DefaultDirName={localappdata}\Programs\Flightroom 4 Preview
DefaultGroupName=Flightroom 4.0
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\out
OutputBaseFilename=Flightroom-4.0-Setup-{#Version}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\flightroom4.exe
UninstallDisplayName=Flightroom 4.0
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Tasks]
Name: "desktopicon"; Description: "Put a shortcut on the desktop"; Flags: unchecked

[Files]
Source: "..\target\release\flightroom4.exe"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; Shortcuts from the preview builds, which had "preview" in their name.
Type: files; Name: "{userprograms}\Flightroom 4.0 preview.lnk"
Type: files; Name: "{userdesktop}\Flightroom 4.0 preview.lnk"

[Icons]
Name: "{userprograms}\Flightroom 4.0"; Filename: "{app}\flightroom4.exe"; AppUserModelID: "Jaewon.Flightroom4"
Name: "{userdesktop}\Flightroom 4.0"; Filename: "{app}\flightroom4.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\flightroom4.exe"; Description: "Open Flightroom 4.0"; Flags: nowait postinstall skipifsilent
; An update started with "Restart now" opens the new version when it's done.
Filename: "{app}\flightroom4.exe"; Flags: nowait skipifnotsilent; Check: ShouldRelaunch

[Code]
function ShouldRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;
