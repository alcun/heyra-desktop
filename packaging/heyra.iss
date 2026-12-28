; Windows installer: HeyraSetup.exe. For the signed-in user only, so no admin prompt.
; Built by CI: iscc /DVersion=0.7.0 packaging\heyra.iss
#ifndef Version
  #error Pass /DVersion=x.y.z
#endif

[Setup]
AppId={{6E0C1B0D-6B0B-4E1B-9B52-2F4B7E7A31C5}
AppName=Heyra
AppVersion={#Version}
AppPublisher=alcun
AppPublisherURL=https://heyra.alcun.dev
DefaultDirName={localappdata}\Programs\Heyra
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
CloseApplications=no
SetupIconFile=..\assets\heyra.ico
UninstallDisplayIcon={app}\heyra.exe
OutputDir=..\target\package
OutputBaseFilename=HeyraSetup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "..\target\release\heyra.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Heyra"; Filename: "{app}\heyra.exe"

[Run]
Filename: "{app}\heyra.exe"; Description: "Open Heyra"; Flags: nowait postinstall

[Code]
// Heyra lives in the notification area with no window to close, and a running exe can't be replaced.
procedure StopHeyra;
var Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM heyra.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopHeyra;
  Result := '';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then begin
    StopHeyra;
    // Start with Windows, which Heyra turns on itself. Takes and settings in %APPDATA%\Heyra stay.
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Heyra');
  end;
end;
