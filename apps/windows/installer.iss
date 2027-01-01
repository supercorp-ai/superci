; SuperCI for Windows' installer (Inno Setup): for the person alone (no administrator), into their programs folder;
; the app, its native library and superci-host side by side; opened at sign-in when they ask (the app's own setting
; after that). Uninstalling closes the app, has it give up its links and its start at sign-in, and stops its host. Built
; by the publish workflow:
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
// SuperCI's folder, where superci-host and the app look for it: SUPERCI_HOME, else .superci in the person's folder.
function SuperCIHome: String;
begin
  Result := GetEnv('SUPERCI_HOME');
  if (Result = '') and (GetEnv('HOME') <> '') then Result := GetEnv('HOME') + '\.superci';
  if Result = '' then Result := GetEnv('USERPROFILE') + '\.superci';
end;

// Whether a program runs from this file: nothing may write to it then.
function Runs(const Name: String): Boolean;
var
  F: TFileStream;
begin
  Result := False;
  if not FileExists(Name) then Exit;
  try
    F := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
    F.Free;
  except
    Result := True;
  end;
end;

// The app closed first, or it goes on and its files stay: told through its icon's window (Tray.cs), which quits it. One
// that does not hear that (up to 0.33.1, or hung) is ended after five seconds.
procedure CloseApp;
var
  App: String;
  Icon: HWND;
  I, Code: Integer;
begin
  App := ExpandConstant('{app}\SuperCI.exe');
  if not Runs(App) then Exit;
  Icon := FindWindowByClassName('SuperCI.Tray');
  if Icon <> 0 then PostMessage(Icon, 16, 0, 0);
  for I := 1 to 150 do
  begin
    if I = 50 then Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM SuperCI.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Sleep(100);
    if not Runs(App) then Exit;
  end;
end;

// Then its host, by the copy the app ran, in SuperCI's folder: its service stopped, or, when the person says so, all of
// what it keeps for jobs deleted too (more than 50 GB with GitHub's full image).
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Home, Host: String;
  Code: Integer;
begin
  if Step <> usUninstall then Exit;
  CloseApp;
  // (What the app registered itself: its links, and to be opened at sign-in where that was turned on in it.)
  Exec(ExpandConstant('{app}\SuperCI.exe'), '--forget', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Home := SuperCIHome;
  Host := Home + '\bin\superci-host.exe';
  if not FileExists(Host) then Exit;
  if UninstallSilent or not DirExists(Home + '\host') or (MsgBox('Delete the images and caches SuperCI keeps for jobs too, and take this PC out of its workspaces?' + #13#10#13#10 +
    'They can take more than 50 GB. Choose No to keep them for the next time you install SuperCI.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES) then
  begin
    Exec(Host, 'service delete', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Exit;
  end;
  if not Exec(Host, 'delete --all --confirm', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
  begin
    Exec(Host, 'service delete', '', SW_HIDE, ewWaitUntilTerminated, Code);
    MsgBox('Some of it could not be deleted. It is in ' + Home + '\host, which you can delete yourself.', mbInformation, MB_OK);
    Exit;
  end;
  DelTree(Home + '\bin\superci-host*', False, True, False);
  DeleteFile(Home + '\host-at');
  RemoveDir(Home + '\bin');
  RemoveDir(Home);
  // (And the app's own settings and log.)
  DelTree(ExpandConstant('{userappdata}\SuperCI'), True, True, True);
  DelTree(ExpandConstant('{localappdata}\SuperCI'), True, True, True);
end;
