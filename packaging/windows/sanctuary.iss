; Built by tools/package.py, which passes /DVersion, /DSource (the assembled folder), /DGameFolder and /DVersionCheckFolder.

#define Name "Sanctuary"
#define Server "sanctuary-server.exe"
; The SID of the account "NT SERVICE\Sanctuary", which Windows derives from the service's name
; (`sc showsid Sanctuary`). Security descriptors take no account names.
#define ServiceSid "S-1-5-80-805352295-2131072559-2064210372-910535656-1438105269"
; The update helper (apps/updater; the server knows the service by crates/update's HELPER_SERVICE).
#define Helper "SanctuaryUpdater"
#define HelperProgram "sanctuary-updater.exe"
; The system and administrators as for the service below; Sanctuary's own account may only start it and ask about it.
#define HelperRights "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCRPRC;;;" + ServiceSid + ")"
; Full control for the system and administrators as Windows sets it by default; interactive users
; may also query and start the service (stopping goes through the server's own API). The service's
; own account is not listed: who takes over the server must not be able to make it run as another.
#define ServiceRights "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)"
; Time Windows gives the service at shutdown, for the final saves and the database, in ms.
#define PreshutdownMs 150000
; The service is registered to start with Windows. This file in its data folder switches that off:
; it then stops at once unless whoever starts it passes StartArgument. The server knows both by
; the same names (crates/service/src/startup.rs, crates/platform/src/service.rs).
#define StartByHandFile "start-by-hand"
#define StartArgument "now"

[Setup]
AppId={{6F1C7C0E-52B5-4E0B-9C44-7A2B0D9B8E51}
AppName={#Name}
AppVersion={#Version}
DefaultDirName={autopf}\{#Name}
; The service runs from this folder, so it must be one that only administrators can write to.
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
Compression=lzma2
SolidCompression=yes
; Setup would otherwise end whatever uses a file that it replaces, the helper that runs it
; included. What has to end or move aside is named in PrepareToInstall.
CloseApplications=no
SetupIconFile=..\..\apps\window\icon.ico
UninstallDisplayIcon={app}\Sanctuary.exe
WizardStyle=modern

[Tasks]
; Only for a new installation: an update keeps what was chosen on the admin pages.
Name: "startup"; Description: "Start Sanctuary when Windows starts"; Check: IsNewInstall
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; The files of Diablo II 1.14d that the program needs, read straight from their folders: the four
; that the engine needs (GAME_FILES of apps/control/src/admin/problems.rs) and the one for the logon.
; A missing one stops the compilation. Their archives are compressed already.
#if GetVersionNumbersString(GameFolder + "\Game.exe") != "1.14.3.71"
  #pragma error GameFolder + "\Game.exe is missing or not version 1.14d (file version 1.14.3.71)."
#endif
Source: "{#GameFolder}\Game.exe"; DestDir: "{app}\game"; Flags: ignoreversion nocompression
Source: "{#GameFolder}\Patch_D2.mpq"; DestDir: "{app}\game"; Flags: ignoreversion nocompression
Source: "{#GameFolder}\d2exp.mpq"; DestDir: "{app}\game"; Flags: ignoreversion nocompression
Source: "{#GameFolder}\d2data.mpq"; DestDir: "{app}\game"; Flags: ignoreversion nocompression
Source: "{#VersionCheckFolder}\CheckRevision.mpq"; DestDir: "{app}\game"; Flags: ignoreversion nocompression

[Dirs]
; Where the helper works and leaves its result. Like all of {app}, only administrators write here.
Name: "{app}\update"

[UninstallDelete]
Type: filesandordirs; Name: "{app}\update"
Type: files; Name: "{app}\*.old"
; The game's files, whether an installer brought them or the owner put them there.
Type: filesandordirs; Name: "{app}\game"

[InstallDelete]
; The pages' files are named after their content, so old ones would pile up.
Type: filesandordirs; Name: "{app}\admin-ui"
; Programs that an earlier update renamed. One that still runs stays until the next time.
Type: files; Name: "{app}\*.old"

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\Sanctuary.exe"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\Sanctuary.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Sanctuary.exe"; Description: "Open {#Name}"; Flags: nowait postinstall skipifsilent

[Code]
const
  NoSuchService = 1060;
  NotStarted = 2;
  { OwnerCheck ends with 0 if the folder named by the variable is one that an installation left: a
    folder, no link, owned by the administrators or the system, which an ordinary user cannot
    arrange. It needs no PowerShell modules and must hold no double quote. }
  OwnerCheckVariable = 'SANCTUARY_STATE_DIR';
  OwnerCheck =
    '$ErrorActionPreference = ''Stop''; ' +
    '$d = [IO.DirectoryInfo]$env:SANCTUARY_STATE_DIR; ' +
    'if (-not $d.Exists -or ($d.Attributes -band [IO.FileAttributes]::ReparsePoint)) { exit 3 }; ' +
    '$o = [IO.Directory]::GetAccessControl($d.FullName).GetOwner([Security.Principal.SecurityIdentifier]).Value; ' +
    'if (@(''S-1-5-32-544'', ''S-1-5-18'') -notcontains $o) { exit 3 }';

var
  NewInstall: Boolean;

function SetEnvironmentVariable(Name, Value: String): Boolean;
  external 'SetEnvironmentVariableW@kernel32.dll stdcall';

function System32(Program_: String): String;
begin
  Result := ExpandConstant('{sys}\') + Program_;
end;

function Execute(Program_, Params: String): Integer;
begin
  if not Exec(System32(Program_), Params, '', SW_HIDE, ewWaitUntilTerminated, Result) then
    RaiseException('Cannot run ' + Program_);
  Log(Program_ + ' ' + Params + ' -> ' + IntToStr(Result));
end;

procedure Require(Program_, Params: String);
var
  Code: Integer;
begin
  Code := Execute(Program_, Params);
  if Code <> 0 then
    RaiseException(Program_ + ' ' + Params + ' failed with code ' + IntToStr(Code));
end;

function ServiceExists: Boolean;
begin
  Result := Execute('sc.exe', 'query {#Name}') <> NoSuchService;
end;

function IsNewInstall: Boolean;
begin
  Result := NewInstall;
end;

function StateFolder: String;
begin
  Result := ExpandConstant('{commonappdata}\{#Name}');
end;

{ Accounts, characters and keys: private to administrators, the system and whom AlsoGrant names. }
procedure SecureStateFolder(AlsoGrant: String);
begin
  Require('icacls.exe', '"' + StateFolder + '" /setowner *S-1-5-32-544');
  Require('icacls.exe', '"' + StateFolder + '" /inheritance:r /grant:r *S-1-5-18:(OI)(CI)F *S-1-5-32-544:(OI)(CI)F' + AlsoGrant);
end;

function IsEmptyFolder(Folder: String): Boolean;
var
  Found: TFindRec;
begin
  Result := True;
  if not FindFirst(Folder + '\*', Found) then
    RaiseException('Cannot read ' + Folder);
  try
    repeat
      if (Found.Name <> '.') and (Found.Name <> '..') then
        Result := False;
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ Any user may make folders in ProgramData, and one made in advance could name their own program
  as the engine. So a new installation takes only a folder that it makes itself or that an earlier
  installation left. }
procedure ClaimStateFolder;
var
  Refusal: String;
begin
  Refusal := 'The folder ' + StateFolder + ' already exists and was not made by an installation of {#Name}. Rename or delete it, then run this installer again.';
  if CreateDir(StateFolder) then begin
    { Windows refuses rights for a service that does not exist yet: RegisterService adds them. }
    SecureStateFolder('');
    if not IsEmptyFolder(StateFolder) then begin
      { Something was put in before the rights were set. Giving the folder to the users makes the
        next run refuse it too. }
      Require('icacls.exe', '"' + StateFolder + '" /setowner *S-1-5-32-545');
      RaiseException(Refusal);
    end;
    exit;
  end;
  if not SetEnvironmentVariable(OwnerCheckVariable, StateFolder) then
    RaiseException('Cannot check ' + StateFolder);
  if Execute('WindowsPowerShell\v1.0\powershell.exe', '-NoProfile -NonInteractive -Command "' + OwnerCheck + '"') <> 0 then
    RaiseException(Refusal);
end;

function InitializeSetup: Boolean;
begin
  NewInstall := not ServiceExists;
  Result := True;
end;

{ `net stop` waits until the service has stopped; it fails harmlessly when it was not running. }
procedure StopService;
var
  Code: Integer;
begin
  Code := Execute('net.exe', 'stop {#Name}');
  if (Code <> 0) and (Code <> NotStarted) then
    RaiseException('The {#Name} service did not stop (code ' + IntToStr(Code) + ').');
end;

procedure CloseWindowApp;
begin
  { Fails when the window is not open. }
  Execute('taskkill.exe', '/F /IM Sanctuary.exe');
end;

{ Windows lets a program that runs be renamed, but not replaced. The updater looks for the same
  ending, ".old" (apps/updater/src/files.rs). }
procedure MoveAside(Program_: String);
var
  Path: String;
begin
  Path := ExpandConstant('{app}\') + Program_;
  if FileExists(Path) and not RenameFile(Path, Path + '.' + GetDateTimeString('yyyymmddhhnnss', #0, #0) + '.old') then
    RaiseException('Cannot rename ' + Path);
end;

{ What a helper that was ended midway left, and its result, which this installation outdates. Not
  in a silent run: the helper's own is one, and runs this installer from there. }
procedure ClearHelperLeftovers;
var
  Folder: String;
begin
  Folder := ExpandConstant('{app}\update');
  DelTree(Folder + '\work', True, True, True);
  DelTree(Folder + '\previous', True, True, True);
  DeleteFile(Folder + '\result.json');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  try
    { A silent update leaves the window open: it sees its file replaced and restarts itself once
      the new server answers, so that the owner sees the update finish. }
    if not WizardSilent then begin
      CloseWindowApp;
      ClearHelperLeftovers;
    end;
    if NewInstall then
      ClaimStateFolder
    else
      StopService;
    if WizardSilent then
      MoveAside('Sanctuary.exe');
    { The helper runs while a silent update replaces it. }
    MoveAside('{#HelperProgram}');
  except
    Result := GetExceptionMessage;
  end;
end;

procedure RemoveFirewallRule;
begin
  { Fails when there is no such rule. }
  Execute('netsh.exe', 'advfirewall firewall delete rule name="{#Name}"');
end;

{ For the program, whichever ports are chosen; all else it opens listens on this computer only. }
procedure AddFirewallRule;
begin
  Require('netsh.exe', 'advfirewall firewall add rule name="{#Name}" dir=in action=allow protocol=TCP program="' + ExpandConstant('{app}\{#Server}') + '"');
end;

procedure RegisterHelper;
var
  Command: String;
begin
  Command := 'binPath= "\"' + ExpandConstant('{app}\{#HelperProgram}') + '\"" obj= LocalSystem start= demand';
  if Execute('sc.exe', 'query {#Helper}') = NoSuchService then
    Require('sc.exe', 'create {#Helper} ' + Command + ' DisplayName= "{#Name} update"')
  else
    Require('sc.exe', 'config {#Helper} ' + Command);
  Require('sc.exe', 'description {#Helper} "Installs an update of {#Name} when its owner asks for one."');
  Require('sc.exe', 'sdset {#Helper} {#HelperRights}');
end;

procedure RegisterService;
var
  Command, State, Data, Marker: String;
begin
  Command := 'binPath= "\"' + ExpandConstant('{app}\{#Server}') + '\" service"';
  if NewInstall then
    Require('sc.exe', 'create {#Name} ' + Command + ' obj= "NT SERVICE\{#Name}" DisplayName= "{#Name}" start= auto')
  else
    Require('sc.exe', 'config {#Name} ' + Command + ' start= auto');
  Require('sc.exe', 'config {#Name} depend= Tcpip/Afd');
  Require('sc.exe', 'description {#Name} "Private Diablo II realm and its game servers."');
  Require('sc.exe', 'sidtype {#Name} unrestricted');
  { Restart after a crash or a failed start, waiting longer each time; count afresh after a day. }
  Require('sc.exe', 'failure {#Name} reset= 86400 actions= restart/5000/restart/30000/restart/60000');
  { A stop asked for ends without an error and so is left alone. }
  Require('sc.exe', 'failureflag {#Name} 1');
  Require('sc.exe', 'sdset {#Name} {#ServiceRights}');
  if not RegWriteDWordValue(HKLM, 'SYSTEM\CurrentControlSet\Services\{#Name}', 'PreshutdownTimeout', {#PreshutdownMs}) then
    RaiseException('Cannot set the shutdown time of the service.');

  State := StateFolder;
  if not ForceDirectories(State) then
    RaiseException('Cannot create ' + State);
  SecureStateFolder(' *{#ServiceSid}:(OI)(CI)F');

  { An update keeps the choice; a new installation may find the file of an earlier one. }
  Data := State + '\data';
  Marker := Data + '\{#StartByHandFile}';
  if NewInstall then
    if WizardIsTaskSelected('startup') then begin
      if FileExists(Marker) and not DeleteFile(Marker) then
        RaiseException('Cannot delete ' + Marker);
    end else if not (ForceDirectories(Data) and SaveStringToFile(Marker, '', False)) then
      RaiseException('Cannot create ' + Marker);

  RemoveFirewallRule;
  AddFirewallRule;
  { Before the start: the server may ask about it at once. }
  RegisterHelper;
  Require('sc.exe', 'start {#Name} {#StartArgument}');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RegisterService;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  State: String;
begin
  if CurUninstallStep = usUninstall then begin
    CloseWindowApp;
    { An installation that failed may have left no service. }
    if ServiceExists then begin
      StopService;
      Require('sc.exe', 'delete {#Name}');
    end;
    if Execute('sc.exe', 'query {#Helper}') <> NoSuchService then
      Require('sc.exe', 'delete {#Helper}');
    RemoveFirewallRule;
  end;
  if CurUninstallStep = usPostUninstall then begin
    State := StateFolder;
    if DirExists(State) and (SuppressibleMsgBox('Also delete all accounts, characters, settings and the database in ' + State + '?' + #13#10#13#10 + 'This cannot be undone. Choose No to keep them for a later installation.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
      if not DelTree(State, True, True, True) then
        MsgBox('Not everything in ' + State + ' could be deleted.', mbError, MB_OK);
  end;
end;
