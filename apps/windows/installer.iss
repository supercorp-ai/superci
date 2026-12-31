; SuperCI for Windows' installer (Inno Setup): for the person alone (no administrator), into their programs folder;
; the app, its native library and superci-host side by side; opened at sign-in when they ask (the app's own setting
; after that). Uninstalling stops its host first. Built by the publish workflow:
;   iscc /DVersion=0.27.0 /DFiles=out /DOut=host apps\windows\installer.iss
#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Files
  #define Files "out"
#endif
#ifndef Out
  #define Out "."
#endif

[Setup]
AppId={{333CDF33-FEB9-4C35-A4B8-857A634D3DCA}
AppName=SuperCI
AppVersion={#Version}
AppVerName=SuperCI {#Version}
AppPublisher=Supercorp
AppPublisherURL=https://superci.dev
AppSupportURL=https://github.com/supercorp-ai/superci/issues
DefaultDirName={localappdata}\Programs\SuperCI
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#Out}
OutputBaseFilename=SuperCI-windows-x64-setup
SetupIconFile=Assets\SuperCI.ico
UninstallDisplayIcon={app}\SuperCI.exe
UninstallDisplayName=SuperCI
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no

[Tasks]
Name: "signin"; Description: "Open SuperCI when I sign in (it runs jobs while it is open)"

[Files]
Source: "{#Files}\*"; Excludes: "version"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; (Its version, named: a file with no extension, which its host reads to update it.)
Source: "{#Files}\version"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\SuperCI"; Filename: "{app}\SuperCI.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "SuperCI"; ValueData: """{app}\SuperCI.exe"" --background"; Tasks: signin; Flags: uninsdeletevalue

[Run]
Filename: "{app}\SuperCI.exe"; Description: "Open SuperCI"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
// Its host stopped first: the service the app made, by the copy it ran, in SuperCI's folder (where superci-host and the
// app look for it: SUPERCI_HOME, else .superci in the person's folder).
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Host: String;
  Code: Integer;
begin
  if Step <> usUninstall then Exit;
  Host := GetEnv('SUPERCI_HOME');
  if (Host = '') and (GetEnv('HOME') <> '') then Host := GetEnv('HOME') + '\.superci';
  if Host = '' then Host := GetEnv('USERPROFILE') + '\.superci';
  Host := Host + '\bin\superci-host.exe';
  if FileExists(Host) then Exec(Host, 'service delete', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
