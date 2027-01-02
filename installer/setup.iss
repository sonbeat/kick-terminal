; iscc /DSrc=<kick-terminal.exe> /DAppVer=0.1.0 installer\setup.iss
#define Exe "KICK Terminal.exe"

[Setup]
AppId={{3E0B7F64-58C2-4C1D-9A7E-6B1D0F2C84A9}
AppName=KICK Terminal
AppVersion={#AppVer}
AppPublisher=KICK
AppPublisherURL=https://github.com/sonbeat/kick-terminal
VersionInfoCompany=KICK
VersionInfoVersion={#AppVer}
DefaultDirName={localappdata}\KICK Terminal
PrivilegesRequired=lowest
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\target\setup
OutputBaseFilename=KICK-Terminal-Setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern dark
WizardImageFile=side.png
WizardSmallImageFile=small.png
SetupIconFile=..\desktop\assets\icon.ico
UninstallDisplayIcon={app}\{#Exe}
; tự đóng app ở [Code]
CloseApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "vi"; MessagesFile: "Vietnamese.isl"

[CustomMessages]
en.CloseApp=KICK Terminal is running, or Claude is using it. Close it to continue? Open SSH sessions will be disconnected.
vi.CloseApp=KICK Terminal đang chạy, hoặc Claude đang dùng nó. Đóng lại để tiếp tục? Các phiên SSH đang mở sẽ bị ngắt.

[Tasks]
Name: "desktop"; Description: "{cm:CreateDesktopIcon}"

[Files]
Source: "{#Src}"; DestDir: "{app}"; DestName: "{#Exe}"; Flags: ignoreversion
Source: "..\desktop\assets\OFL-*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
; có sẵn thì giữ, app tự đổi màu icon
Name: "{autoprograms}\KICK Terminal"; Filename: "{app}\{#Exe}"; Check: Fresh('{autoprograms}')
Name: "{autodesktop}\KICK Terminal"; Filename: "{app}\{#Exe}"; Tasks: desktop; Check: Fresh('{autodesktop}')

[Run]
Filename: "{app}\{#Exe}"; Parameters: "refresh-icon"; Flags: runhidden
Filename: "{app}\{#Exe}"; Description: "{cm:LaunchProgram,KICK Terminal}"; Flags: nowait postinstall skipifsilent

[Code]
function Fresh(Dir: String): Boolean;
begin
  Result := not FileExists(ExpandConstant(Dir) + '\KICK Terminal.lnk');
end;

function CloseApp: Boolean;
var
  Wmi, Procs: Variant;
  Path: String;
  I: Integer;
begin
  Result := True;
  Path := ExpandConstant('{app}\{#Exe}');
  StringChangeEx(Path, '\', '\\', True);
  try
    Wmi := CreateOleObject('WbemScripting.SWbemLocator');
    Wmi := Wmi.ConnectServer('.', 'root\cimv2');
    Procs := Wmi.ExecQuery(
      'SELECT * FROM Win32_Process WHERE ExecutablePath="' + Path + '"');
    if Procs.Count = 0 then
      Exit;
    Result := SuppressibleMsgBox(CustomMessage('CloseApp'), mbConfirmation, MB_OKCANCEL, IDOK) = IDOK;
    if not Result then
      Exit;
    for I := 0 to Procs.Count - 1 do
      Procs.ItemIndex(I).Terminate();
    Sleep(500);
  except
    Log(GetExceptionMessage);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if not CloseApp then
    Result := CustomMessage('CloseApp');
end;

function InitializeUninstall: Boolean;
begin
  Result := CloseApp;
end;
