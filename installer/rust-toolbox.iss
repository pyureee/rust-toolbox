; Inno Setup 6 installer script for Rust Toolbox.
; Build with: iscc /DMyAppVersion=0.1.0 /DSourceDir=..\dist\release installer\rust-toolbox.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\dist\release"
#endif

[Setup]
AppId={{7B6F5C4E-3A19-4C8B-9F7E-2D4A6B8C1E05}
AppName=Rust Toolbox
AppVersion={#MyAppVersion}
AppPublisherURL=https://github.com/pyureee/rust-toolbox
AppSupportURL=https://github.com/pyureee/rust-toolbox/issues
AppUpdatesURL=https://github.com/pyureee/rust-toolbox/releases
DefaultDirName={autopf}\Rust Toolbox
DefaultGroupName=Rust Toolbox
OutputBaseFilename=RustToolbox-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
PrivilegesRequired=admin
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\Rust Toolbox.exe

[Files]
; Binaries, protocol data, and app metadata always upgrade in place.
Source: "{#SourceDir}\Rust Toolbox.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\bin\*"; DestDir: "{app}\bin"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\data\*"; DestDir: "{app}\data"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\game-client.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\module-catalog.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\SHA256SUMS.txt"; DestDir: "{app}"; Flags: ignoreversion

; Root user-editable settings are installed only once and kept on uninstall.
Source: "{#SourceDir}\profile.json"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\fast-connect.json"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\camera-control.json"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\desktop-ui.json"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall

; Module static files upgrade in place; user settings and macro files never overwrite.
Source: "{#SourceDir}\modules\*"; DestDir: "{app}\modules"; \
  Excludes: "*\config.json,*\settings.json,*\hp.json,*\mp.json,macro-maker\macros\*.json,\warrior-edge-ui\ui\custom.png"; \
  Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourceDir}\modules\warrior-edge-ui\ui\custom.png"; DestDir: "{app}\modules\warrior-edge-ui\ui"; \
  Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\modules\macro-maker\macros\*.json"; DestDir: "{app}\modules\macro-maker\macros"; \
  Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\modules\config.json"; DestDir: "{app}\modules"; \
  Flags: onlyifdoesntexist uninsneveruninstall recursesubdirs
Source: "{#SourceDir}\modules\settings.json"; DestDir: "{app}\modules"; \
  Flags: onlyifdoesntexist uninsneveruninstall recursesubdirs
Source: "{#SourceDir}\modules\auto-pot\hp.json"; DestDir: "{app}\modules\auto-pot"; \
  Flags: onlyifdoesntexist uninsneveruninstall
Source: "{#SourceDir}\modules\auto-pot\mp.json"; DestDir: "{app}\modules\auto-pot"; \
  Flags: onlyifdoesntexist uninsneveruninstall

[Icons]
Name: "{group}\Rust Toolbox"; Filename: "{app}\Rust Toolbox.exe"
Name: "{autodesktop}\Rust Toolbox"; Filename: "{app}\Rust Toolbox.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{app}\Rust Toolbox.exe"; Description: "Launch Rust Toolbox"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent then
  begin
    if MsgBox('Remove your saved Rust Toolbox settings and logs as well?'#13#10 +
              'Choose No to keep them for a future reinstall.',
              mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
    begin
      DelTree(ExpandConstant('{app}'), True, True, True);
    end;
  end;
end;
