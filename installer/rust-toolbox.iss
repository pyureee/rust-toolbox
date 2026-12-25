; Inno Setup 6 installer for Rust Toolbox.
; Build it with scripts\make-installer.ps1, which passes MyAppVersion and SourceDir.

#ifndef MyAppVersion
  #error Pass /DMyAppVersion=<version>
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<assembled release folder>
#endif

[Setup]
AppId={{7B6F5C4E-3A19-4C8B-9F7E-2D4A6B8C1E05}
AppName=Rust Toolbox
AppVersion={#MyAppVersion}
AppVerName=Rust Toolbox {#MyAppVersion}
AppPublisher=pyureee
AppPublisherURL=https://github.com/pyureee/rust-toolbox
AppSupportURL=https://github.com/pyureee/rust-toolbox/issues
AppUpdatesURL=https://github.com/pyureee/rust-toolbox/releases
DefaultDirName={autopf}\Rust Toolbox
DisableProgramGroupPage=yes
DisableDirPage=no
OutputBaseFilename=RustToolbox-Setup-{#MyAppVersion}
SetupIconFile=..\crates\toolbox-native-gui\assets\toolbox.ico
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; The app itself asks for administrator too.
PrivilegesRequired=admin
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\Rust Toolbox.exe
UninstallDisplayName=Rust Toolbox
; Toolbox may be running while someone installs over it.
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
; The programs and protocol data. Installing over an older version replaces them.
Source: "{#SourceDir}\Rust Toolbox.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\bin\*"; DestDir: "{app}\bin"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\data\*"; DestDir: "{app}\data"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\game-client.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\module-catalog.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\SHA256SUMS.txt"; DestDir: "{app}"; Flags: ignoreversion

; The big files of the mods it comes with. Nobody edits these.
Source: "{#SourceDir}\modules\ping-remover-legacy\skills\*"; DestDir: "{app}\modules\ping-remover-legacy\skills"; Flags: ignoreversion recursesubdirs
Source: "{#SourceDir}\modules\ping-remover-legacy\skills.json"; DestDir: "{app}\modules\ping-remover-legacy"; Flags: ignoreversion
Source: "{#SourceDir}\modules\ping-remover-legacy\files-version.txt"; DestDir: "{app}\modules\ping-remover-legacy"; Flags: ignoreversion
Source: "{#SourceDir}\modules\shinra-meter-asura\resources\*"; DestDir: "{app}\modules\shinra-meter-asura\resources"; Excludes: "\config\*"; Flags: ignoreversion recursesubdirs
Source: "{#SourceDir}\modules\shinra-meter-asura\files-version.txt"; DestDir: "{app}\modules\shinra-meter-asura"; Flags: ignoreversion

; Everything people can change is only written if it isn't there: the list of mods, settings, events.
Source: "{#SourceDir}\*.json"; DestDir: "{app}"; Excludes: "game-client.json,module-catalog.json"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\modules\*"; DestDir: "{app}\modules"; Excludes: "files-version.txt,\ping-remover-legacy\skills\*,\ping-remover-legacy\skills.json,\shinra-meter-asura\resources\data\*,\shinra-meter-asura\resources\icons\*,\shinra-meter-asura\resources\img\*,\shinra-meter-asura\resources\sound\*,\shinra-meter-asura\resources\locales\*,\shinra-meter-asura\resources\artwork-manifest.json"; Flags: onlyifdoesntexist uninsneveruninstall recursesubdirs createallsubdirs
; Starter downloaded mods (e.g., Ping Remover). App updates never touch plugins\.
Source: "{#SourceDir}\plugins\*"; DestDir: "{app}\plugins"; Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{autoprograms}\Rust Toolbox"; Filename: "{app}\Rust Toolbox.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Rust Toolbox"; Filename: "{app}\Rust Toolbox.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
; shellexec, because the app asks for administrator by itself.
Filename: "{app}\Rust Toolbox.exe"; Description: "{cm:LaunchProgram,Rust Toolbox}"; Flags: shellexec nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Folders, Files: TStringList;
  I: Integer;
begin
  if (CurUninstallStep <> usPostUninstall) or UninstallSilent then
    exit;
  if MsgBox('Also delete your mods, settings and logs?'#13#10 +
            'Choose No to keep them for next time.',
            mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then
    exit;
  { Only what belongs to Toolbox, in case someone installed into a folder with other things. }
  Folders := TStringList.Create;
  Files := TStringList.Create;
  try
    Folders.CommaText := 'bin,data,modules,plugins,logs,update,desktop-history,mod-packs';
    for I := 0 to Folders.Count - 1 do
      DelTree(ExpandConstant('{app}\') + Folders[I], True, True, True);
    Files.CommaText := 'profile.json,fast-connect.json,camera-control.json,desktop-ui.json,game-client.json,module-catalog.json,native.lock';
    for I := 0 to Files.Count - 1 do
      DeleteFile(ExpandConstant('{app}\') + Files[I]);
    RemoveDir(ExpandConstant('{app}'));
  finally
    Folders.Free;
    Files.Free;
  end;
end;
