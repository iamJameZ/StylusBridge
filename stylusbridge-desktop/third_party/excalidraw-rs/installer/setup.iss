; Made by build.ps1 with Inno Setup, https://jrsoftware.org/isinfo.php
#ifndef Version
  #error Run build.ps1, which knows the version
#endif

[Setup]
AppId={{6F0C1B52-7C0E-4B0B-9E55-3B1D6B0A21C4}
AppName=Excalidraw RS
AppVersion={#Version}
AppVerName=Excalidraw RS {#Version}
AppPublisher=Venom-a
VersionInfoVersion={#Version}
DefaultDirName={autopf}\Excalidraw RS
DisableProgramGroupPage=yes
; for the user alone, without an administrator, unless they choose otherwise
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesAssociations=yes
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\excalidraw-rs.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
SourceDir=.
OutputDir=..\target\dist
OutputBaseFilename=excalidraw-rs-{#Version}-setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ar"; MessagesFile: "compiler:Languages\Arabic.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "pt"; MessagesFile: "compiler:Languages\Portuguese.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"

[Tasks]
Name: "desktop"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked
; not by itself if another app opens them already
Name: "files"; Description: "{cm:AssocFileExtension,Excalidraw RS,.excalidraw}"; Check: not OtherApp
Name: "filesother"; Description: "{cm:AssocFileExtension,Excalidraw RS,.excalidraw}"; Flags: unchecked; Check: OtherApp

[Files]
Source: "..\target\dist\release\excalidraw-rs.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Excalidraw RS"; Filename: "{app}\excalidraw-rs.exe"
Name: "{autodesktop}\Excalidraw RS"; Filename: "{app}\excalidraw-rs.exe"; Tasks: desktop

[Registry]
Root: HKA; Subkey: "Software\Classes\ExcalidrawRS.Drawing"; ValueType: string; ValueData: "Excalidraw"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\ExcalidrawRS.Drawing\DefaultIcon"; ValueType: string; ValueData: "{app}\excalidraw-rs.exe,0"
Root: HKA; Subkey: "Software\Classes\ExcalidrawRS.Drawing\shell\open\command"; ValueType: string; ValueData: """{app}\excalidraw-rs.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.excalidraw\OpenWithProgids"; ValueType: string; ValueName: "ExcalidrawRS.Drawing"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.excalidraw"; ValueType: string; ValueData: "ExcalidrawRS.Drawing"; Tasks: files or filesother

[Run]
Filename: "{app}\excalidraw-rs.exe"; Description: "{cm:LaunchProgram,Excalidraw RS}"; Flags: nowait postinstall skipifsilent
; the app updates itself, and is there again afterwards
Filename: "{app}\excalidraw-rs.exe"; Flags: nowait runasoriginaluser; Check: Updating

[UninstallDelete]
Type: files; Name: "{app}\excalidraw-rs.exe.old*"

[Code]
const
  Ours = 'ExcalidrawRS.Drawing';
  Extension = 'Software\Classes\.excalidraw';
  Details = 'Software\Classes\ExcalidrawRS.Drawing';

{ what opened drawings before this app }
function Before: String;
begin
  if not RegQueryStringValue(HKA, Extension, '', Result) then
    Result := '';
end;

function OtherApp: Boolean;
var
  Now: String;
begin
  Result := RegQueryStringValue(HKCR, '.excalidraw', '', Now) and (Now <> '') and (Now <> Ours);
end;

{ started by the app itself }
function Updating: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

function InUse(Name: String): Boolean;
var
  F: TFileStream;
begin
  Result := False;
  if FileExists(Name) then
    try
      F := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
      F.Free;
    except
      Result := True;
    end;
end;

{ Whether its window is open, rather than that an AI app has it running without one. }
function IsOpen(App: String): Boolean;
var
  Windows, All, One: Variant;
  Place, Command: String;
  I: Integer;
begin
  Result := False;
  try
    Windows := CreateOleObject('WbemScripting.SWbemLocator');
    Windows := Windows.ConnectServer('.', 'root\cimv2');
    All := Windows.ExecQuery(
      'SELECT ExecutablePath, CommandLine FROM Win32_Process WHERE Name = ''excalidraw-rs.exe''');
    for I := 0 to All.Count - 1 do
    begin
      One := All.ItemIndex(I);
      if not VarIsNull(One.ExecutablePath) and not VarIsNull(One.CommandLine) then
      begin
        Place := One.ExecutablePath;
        Command := One.CommandLine;
        if (CompareText(Place, App) = 0) and (Pos('--mcp', Command) = 0) then
          Result := True;
      end;
    end;
  except
    Log('The running programs are unknown: ' + GetExceptionMessage);
  end;
end;

var
  { the program, and where it's put while it's being replaced }
  App, Aside: String;

{ Setup looks for files in use after this. AI apps may have the program running for long,
  without a window: they keep the old one, which can't be replaced but renamed. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  I: Integer;
begin
  Result := '';
  App := ExpandConstant('{app}\excalidraw-rs.exe');
  { an update is started by the window that's closing }
  if not Updating then
    while IsOpen(App) do
      if SuppressibleMsgBox(FmtMessage(SetupMessage(msgSetupAppRunningError), ['Excalidraw RS']), mbError, MB_OKCANCEL, IDCANCEL) <> IDOK then
      begin
        Result := SetupMessage(msgSetupAborted);
        Exit;
      end;
  DelTree(App + '.old*', False, True, False);
  for I := 1 to 50 do
    if (Updating or (I <= 10)) and InUse(App) then
      Sleep(100);
  I := 1;
  while FileExists(App + '.old' + IntToStr(I)) do
    I := I + 1;
  if InUse(App) and RenameFile(App, App + '.old' + IntToStr(I)) then
    Aside := App + '.old' + IntToStr(I);
end;

{ puts it back if there's no new one after all }
procedure DeinitializeSetup;
begin
  if (Aside <> '') and not FileExists(App) then
    RenameFile(Aside, App);
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if (Step = ssInstall) and (Before <> Ours) then
    RegWriteStringValue(HKA, Details, 'Before', Before);
end;

{ puts it back, unless another app has taken over since }
procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Old: String;
begin
  if (Step = usUninstall) and (Before = Ours) then
  begin
    if RegQueryStringValue(HKA, Details, 'Before', Old) and (Old <> '') then
      RegWriteStringValue(HKA, Extension, '', Old)
    else
      RegDeleteValue(HKA, Extension, '');
  end;
end;
