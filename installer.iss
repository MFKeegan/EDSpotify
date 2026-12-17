; Inno Setup script. Run build.ps1 rather than compiling this directly.
#ifndef Version
  #define Version "0.0.0"
#endif

[Setup]
; Identifies the app across versions, so never change it.
AppId={{7C0B1B0E-5B0F-4C55-9E0B-3E6E4B8D2A61}
AppName=EDSpotify
AppVersion={#Version}
AppVerName=EDSpotify {#Version}
AppPublisher=EDSpotify
; Just for this user, so no administrator prompt. The app writes its settings
; next to itself, which needs a folder the user owns.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\EDSpotify
DisableDirPage=no
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
MinVersion=10.0
WizardStyle=modern
WizardSmallImageFile=assets\wizard.bmp
SetupIconFile=assets\app.ico
UninstallDisplayIcon={app}\EDSpotify.exe
OutputDir=dist
OutputBaseFilename=EDSpotify-Setup-{#Version}
Compression=lzma2/max
SolidCompression=yes
; PrepareToInstall below closes the app properly instead.
CloseApplications=no

[Tasks]
Name: startup; Description: "Start EDSpotify with Windows"
Name: desktop; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "target\release\EDSpotify.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "src\default_config.ini"; DestDir: "{app}"; DestName: "config.ini"; Flags: onlyifdoesntexist

[Icons]
Name: "{userprograms}\EDSpotify"; Filename: "{app}\EDSpotify.exe"; WorkingDir: "{app}"
Name: "{userstartup}\EDSpotify"; Filename: "{app}\EDSpotify.exe"; WorkingDir: "{app}"; Tasks: startup
Name: "{userdesktop}\EDSpotify"; Filename: "{app}\EDSpotify.exe"; WorkingDir: "{app}"; Tasks: desktop

[Run]
Filename: "{app}\EDSpotify.exe"; Description: "Start EDSpotify now"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\EDSpotify.exe"; Parameters: "--clean-up"; RunOnceId: "CleanUp"

[UninstallDelete]
Type: files; Name: "{app}\config.ini"
Type: files; Name: "{app}\state.txt"
Type: files; Name: "{app}\elite-audio-settings.backup"
; May have been created from the tray menu instead of by this installer.
Type: files; Name: "{userstartup}\EDSpotify.lnk"

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if FileExists(ExpandConstant('{app}\EDSpotify.exe')) then
    Exec(ExpandConstant('{app}\EDSpotify.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
