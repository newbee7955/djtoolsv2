; The compiler is given an isolated directory containing only verified release files.
[Setup]
AppId=Doujiao2.Desktop
AppName={#ProductName}
AppVersion={#HostVersion}
AppVerName={#ProductName} {#ReleaseLabel}
AppPublisher=豆角
AppPublisherURL=https://github.com/newbee7955/djtoolsv2
AppUpdatesURL=https://github.com/newbee7955/djtoolsv2/releases
VersionInfoVersion={#FileVersion}
VersionInfoProductName={#ProductName}
VersionInfoProductTextVersion={#HostVersion}
VersionInfoDescription={#ProductName} {#ReleaseLabel} 安装程序
DefaultDirName={localappdata}\Programs\Doujiao2
DefaultGroupName={#ProductName}
DisableProgramGroupPage=yes
DisableDirPage=auto
DirExistsWarning=no
UsePreviousAppDir=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
AllowNetworkDrive=no
AllowUNCPath=no
WizardStyle=modern
WizardImageFile=wizard-side-100.bmp,wizard-side-150.bmp,wizard-side-200.bmp
WizardSmallImageFile=wizard-small-100.bmp,wizard-small-150.bmp,wizard-small-200.bmp
WizardImageStretch=yes
WizardSizePercent=112,110
SetupIconFile=doujiao.ico
UninstallDisplayIcon={app}\dj-core.exe
UninstallDisplayName={#ProductName} {#ReleaseLabel}
UninstallFilesDir={app}\uninstall
Compression=lzma2/fast
SolidCompression=yes
SetupMutex=Local\Doujiao2.Desktop.Setup
CloseApplications=no
RestartApplications=no
DisableStartupPrompt=yes

[Languages]
Name: "zhCN"; MessagesFile: "compiler:Default.isl,zh-CN.isl"

#ifdef OnlineEdition
[Messages]
SelectDirBrowseLabel=在线版不预装插件。首次启动时联网安装应用设置，其他插件按需下载。请选择独立的空目录，已有的 2.x 配置和文档可继续使用。
StatusExtractFiles=正在解压主程序和共享运行时…
#endif

[Tasks]
Name: "desktopicon"; Description: "在桌面创建快捷方式(&D)"; Flags: unchecked

[Files]
#include "files.iss"

[Icons]
Name: "{userprograms}\{#ProductName}"; Filename: "{app}\dj-core.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\{#ProductName}"; Filename: "{app}\dj-core.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\dj-core.exe"; WorkingDir: "{app}"; Description: "启动{#ProductName}(&L)"; Flags: postinstall nowait skipifsilent; Check: OfferStart

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  BusyText = '豆角 2.x 正在运行。请保存工作，从系统托盘退出豆角，再重试。';

function FileAttributes(Name: String): LongWord;
  external 'GetFileAttributesW@kernel32.dll stdcall';
function OpenForWrite(Name: String; Access, Share, Security, Creation, Flags, Template: LongWord): Integer;
  external 'CreateFileW@kernel32.dll stdcall';
function CloseFileHandle(Handle: Integer): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function Busy(FileName: String): Boolean;
var
  Handle: Integer;
begin
  Result := False;
  if not FileExists(FileName) then exit;
  { OPEN_EXISTING, never truncate or terminate an instance using another profile. }
  Handle := OpenForWrite(FileName, $40000000, 7, 0, 3, 0, 0);
  Result := Handle = -1;
  if not Result then CloseFileHandle(Handle);
end;

function HostBusy(): Boolean;
begin
  Result := Busy(ExpandConstant('{app}\dj-core.exe')) or
            Busy(ExpandConstant('{app}\dj-services.exe'));
end;

function IsLink(Path: String): Boolean;
var
  Attr: LongWord;
begin
  Attr := FileAttributes(Path);
  Result := (Attr <> $FFFFFFFF) and ((Attr and $400) <> 0);
end;

function HasContents(Path: String): Boolean;
var
  Entry: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Path) + '*', Entry) then
  try
    repeat
      if (Entry.Name <> '.') and (Entry.Name <> '..') then begin
        Result := True;
        exit;
      end;
    until not FindNext(Entry);
  finally
    FindClose(Entry);
  end;
end;

function DestinationProblem(Path: String): String;
var
  Old, Profiles: String;
begin
  Result := '';
  Path := RemoveBackslashUnlessRoot(ExpandFileName(Path));
  Profiles := AddBackslash(ExpandConstant('{localappdata}\Doujiao2\profiles'));
  Old := GetPreviousData('InstalledDirectory', '');
  if (Length(Path) > 160) or (Pos('%', Path) > 0) then
    Result := '请选择较短且不含百分号的安装路径。'
  else if (Pos(Lowercase(Profiles), Lowercase(AddBackslash(Path))) = 1) or
          IsLink(Path) or IsLink(Path + '\plugins') or IsLink(Path + '\runtime') or
          IsLink(Path + '\runtime\{#CurrentRuntime}') or
          IsLink(Path + '\uninstall') then
    Result := '请将程序安装到独立的本地目录，避开配置目录和目录链接。'
  else if (Old <> '') and (CompareText(Old, Path) <> 0) then
    Result := '升级时请使用原安装位置。若要迁移，请先卸载原安装版。'
  else if (Old = '') and HasContents(Path) then
    Result := '目标目录已有文件。请选择空目录，避免覆盖免安装版或其他文件。'
  else if CompareStr(GetPreviousData('BuildOrder', ''), '{#BuildOrder}') > 0 then
    Result := '已安装更高版本，无法直接降级。';
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Problem: String;
begin
  Result := True;
  if CurPageID = wpSelectDir then begin
    Problem := DestinationProblem(WizardDirValue);
    Result := Problem = '';
    if not Result then SuppressibleMsgBox(Problem, mbError, MB_OK, IDOK);
  end;
end;


var
  OldFiles: TArrayOfString;

{ Only retire unmodified distribution files recorded by our prior installer.
  Never enumerate a user's data or remove an entire directory tree. }
procedure RetireOldPackages();
var
  Current: AnsiString;
  I, J: Integer;
  Relative, Leaf, Path, Row, Folder, Version: String;
  Valid: Boolean;
begin
  if (GetArrayLength(OldFiles) = 0) or
     (not LoadStringFromFile(ExpandConstant('{app}\SHA256SUMS.txt'), Current)) or
     IsLink(ExpandConstant('{app}\plugins')) or IsLink(ExpandConstant('{app}\runtime')) then exit;
  for I := 0 to GetArrayLength(OldFiles) - 1 do begin
    Row := OldFiles[I];
    if Copy(Row, 65, 2) <> '  ' then continue;
    Relative := Copy(Row, 67, Length(Row));
    if Pos('  ' + Relative, String(Current)) <> 0 then continue;
    if (Relative = 'plugins.json') or (Relative = 'plugins.sig') then begin
      Folder := ExpandConstant('{app}');
      Leaf := Relative;
    end else if Pos('plugins/', Relative) = 1 then begin
      Folder := ExpandConstant('{app}\plugins');
      Leaf := Copy(Relative, 9, Length(Relative));
      if ExtractFileExt(Leaf) <> '.djn' then continue;
    end else if Pos('runtime/', Relative) = 1 then begin
      Leaf := Copy(Relative, 9, Length(Relative));
      J := Pos('/', Leaf);
      if J <= 1 then continue;
      Version := Copy(Leaf, 1, J - 1);
      Valid := (Copy(Version, 1, 2) = '2.') and (Length(Version) <= 32) and
               (Pos('..', Version) = 0) and (Version[Length(Version)] <> '.');
      for J := 1 to Length(Version) do
        if Pos(Version[J], '0123456789.') = 0 then Valid := False;
      if not Valid or (Pos('  runtime/' + Version + '/', String(Current)) <> 0) then continue;
      Folder := ExpandConstant('{app}\runtime\') + Version;
      Leaf := Copy(Leaf, Length(Version) + 2, Length(Leaf));
      if (Leaf <> 'dj-ui.exe') and (Leaf <> 'dj_gpui_v1.dll') and (Leaf <> 'ui.sig') and
         not ((Pos('std-', Leaf) = 1) and (ExtractFileExt(Leaf) = '.dll')) then continue;
    end else continue;
    if (ExtractFileName(Leaf) <> Leaf) or (Pos(':', Leaf) <> 0) or
       (Pos('/', Leaf) <> 0) or (Pos('\', Leaf) <> 0) or IsLink(Folder) then continue;
    Path := AddBackslash(Folder) + Leaf;
    if FileExists(Path) and (not IsLink(Path)) and
       (CompareText(GetSHA256OfFile(Path), Copy(Row, 1, 64)) = 0) then begin
      if DeleteFile(Path) and (Pos('runtime/', Relative) = 1) then
        RemoveDir(Folder);  { succeeds only when already empty }
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    try
      RetireOldPackages();
    except
      Log('Skipped obsolete package cleanup: ' + GetExceptionMessage);
    end;
end;

function OfferStart(): Boolean;
begin
  Result := not CheckForMutexes('Local\Doujiao2.Manager.default');
end;

function IsUpgrade(): Boolean;
begin
  Result := GetPreviousData('InstalledDirectory', '') <> '';
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := IsUpgrade() and ((PageID = wpSelectDir) or (PageID = wpSelectTasks));
end;

procedure InitializeWizard();
begin
  if WizardSilent() then begin
    WizardForm.Caption := '正在更新 {#ProductName}';
    WizardForm.PageNameLabel.Caption := '正在更新 {#ProductName} {#ReleaseLabel}';
    WizardForm.PageDescriptionLabel.Caption := '正在替换程序文件并保留你的配置与数据，请稍候…';
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if WizardSilent() and (CurPageID = wpInstalling) then begin
    WizardForm.Caption := '正在更新 {#ProductName}';
    WizardForm.PageNameLabel.Caption := '正在更新 {#ProductName} {#ReleaseLabel}';
    WizardForm.PageDescriptionLabel.Caption := '正在替换程序文件并保留你的配置与数据，请稍候…';
  end else if (CurPageID = wpReady) and IsUpgrade() then begin
    WizardForm.PageNameLabel.Caption := '准备升级';
    WizardForm.PageDescriptionLabel.Caption := '即将原位升级 {#ProductName} {#ReleaseLabel}';
    WizardForm.ReadyLabel.Caption :=
      '原安装目录：' +
      GetPreviousData('InstalledDirectory', ExpandConstant('{app}')) +
      Chr(13) + Chr(10) + '将保留配置、文档、插件数据与本地模型。单击“升级”继续。';
    WizardForm.NextButton.Caption := '升级(&I)';
  end else if (CurPageID = wpFinished) and (not OfferStart()) then
    WizardForm.FinishedLabel.Caption :=
      '安装已完成。另一份豆角 2.x 仍在运行。请先保存工作并从托盘退出，再从开始菜单打开安装版。';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := DestinationProblem(ExpandConstant('{app}'));
  if (Result = '') and HostBusy() then Result := BusyText;
  SetArrayLength(OldFiles, 0);
  if (Result = '') and (GetPreviousData('Manifest', '') <> '') and
     FileExists(ExpandConstant('{app}\SHA256SUMS.txt')) and
     (GetSHA256OfFile(ExpandConstant('{app}\SHA256SUMS.txt')) = GetPreviousData('Manifest', '')) then
    LoadStringsFromFile(ExpandConstant('{app}\SHA256SUMS.txt'), OldFiles);
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'InstalledDirectory', ExpandConstant('{app}'));
  SetPreviousData(PreviousDataKey, 'Manifest', GetSHA256OfFile(ExpandConstant('{app}\SHA256SUMS.txt')));
  SetPreviousData(PreviousDataKey, 'BuildOrder', '{#BuildOrder}');
end;

function InitializeUninstall(): Boolean;
begin
  Result := not HostBusy();
  if not Result then SuppressibleMsgBox(BusyText, mbError, MB_OK, IDOK);
end;

{ Only unregister shortcuts whose owner AND full command still match this copy. }
procedure RemoveMenus(Base, Arg, Exe: String);
var
  Names: TArrayOfString;
  I: Integer;
  Key, Owner, Command, Icon: String;
begin
  Base := 'Software\Classes\' + Base + '\shell';
  if not RegGetSubkeyNames(HKCU, Base, Names) then exit;
  for I := 0 to GetArrayLength(Names) - 1 do begin
    if Pos('Doujiao2.Knowledge.', Names[I]) <> 1 then continue;
    Key := Base + '\' + Names[I];
    if RegQueryStringValue(HKCU, Key, 'Doujiao2Owner', Owner) and
       (Names[I] = 'Doujiao2.Knowledge.' + Owner) and
       RegQueryStringValue(HKCU, Key + '\command', '', Command) and
       (Command = Exe + ' --profile ' + Owner + ' --open knowledge-base --kb-ingest="' + Arg + '"') and
       RegQueryStringValue(HKCU, Key, 'Icon', Icon) and (Icon = Exe + ',0') then begin
      RegDeleteValue(HKCU, Key + '\command', '');
      RegDeleteKeyIfEmpty(HKCU, Key + '\command');
      RegDeleteValue(HKCU, Key, 'Doujiao2Owner');
      RegDeleteValue(HKCU, Key, 'Icon');
      RegDeleteValue(HKCU, Key, 'MultiSelectModel');
      RegDeleteValue(HKCU, Key, '');
      RegDeleteKeyIfEmpty(HKCU, Key);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Names: TArrayOfString;
  I: Integer;
  Profile, Command, Exe: String;
begin
  if CurUninstallStep <> usPostUninstall then exit;
  Exe := '"' + ExpandConstant('{app}\dj-core.exe') + '"';
  if RegGetValueNames(HKCU, RunKey, Names) then
    for I := 0 to GetArrayLength(Names) - 1 do begin
      if Pos('Doujiao2.', Names[I]) <> 1 then continue;
      Profile := Copy(Names[I], Length('Doujiao2.') + 1, Length(Names[I]));
      if RegQueryStringValue(HKCU, RunKey, Names[I], Command) and
         (Command = Exe + ' --profile ' + Profile + ' --hidden') then
        RegDeleteValue(HKCU, RunKey, Names[I]);
    end;
  RemoveMenus('*', '%1', Exe);
  RemoveMenus('Directory', '%1', Exe);
  RemoveMenus('Directory\Background', '%V', Exe);
end;
