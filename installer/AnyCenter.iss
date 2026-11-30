; AnyCenter Windows installer (Inno Setup 6.4+).
;
; Built by build.bat / the release workflow:
;   ISCC.exe /DAppVersion=0.2.0 installer\AnyCenter.iss
; Output: dist\AnyCenter-<version>-windows-x64-setup.exe
;
; AnyCenter updates itself by running this installer silently with the scope it was
; installed with:
;   AnyCenter-<version>-windows-x64-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CURRENTUSER
; so AppId, the install folder and the privilege model must stay the same across versions.

#ifndef AppVersion
  #error Pass the version: ISCC.exe /DAppVersion=x.y.z installer\AnyCenter.iss
#endif
#define AppName      "AnyCenter"
#define AppPublisher "Antonio Rezende"
#define AppURL       "https://github.com/toim22/AnyCenter"
#define AppExe       "anycenter.exe"

[Setup]
; Fixed for every version (anycenter_catalog::LAUNCHER_INNO_APP_ID). The registry key is
; {4E2B7C1A-9D3F-4A8B-B6E5-0C7D2F1A8E39}_is1, which AnyCenter reads to find its own scope.
AppId={{4E2B7C1A-9D3F-4A8B-B6E5-0C7D2F1A8E39}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
AppCopyright=Copyright (c) {#AppPublisher}
VersionInfoVersion={#AppVersion}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
OutputDir=..\dist
OutputBaseFilename=AnyCenter-{#AppVersion}-windows-x64-setup
SetupIconFile=..\assets\anycenter.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
; Per-user by default (no UAC prompt); the dialog or /ALLUSERS installs for everyone.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline dialog
UsePreviousPrivileges=yes
UsePreviousAppDir=yes
UsePreviousTasks=yes
; AnyCenter is closed by its own update helper; this covers manual upgrades.
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=auto

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
english.AppComment=Installs, updates and launches the Any Suite
english.DesktopIcon=Create a desktop shortcut
english.OpenNow=Open {#AppName}
brazilianportuguese.AppComment=Instala, atualiza e abre os apps da Any Suite
brazilianportuguese.DesktopIcon=Criar um atalho na área de trabalho
brazilianportuguese.OpenNow=Abrir o {#AppName}
spanish.AppComment=Instala, actualiza y abre las apps de Any Suite
spanish.DesktopIcon=Crear un acceso directo en el escritorio
spanish.OpenNow=Abrir {#AppName}

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "{cm:AppComment}"; AppUserModelID: "io.github.toim22.anycenter"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "{cm:AppComment}"; Tasks: desktopicon

[Run]
; Interactive installs offer to open AnyCenter; silent self-updates are relaunched by the helper.
Filename: "{app}\{#AppExe}"; Parameters: "--installation"; Description: "{cm:OpenNow}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Ask a running AnyCenter to quit (single-instance request) before files are removed.
Filename: "{sys}\taskkill.exe"; Parameters: "/IM {#AppExe}"; Flags: runhidden; RunOnceId: "CloseAnyCenter"

[UninstallDelete]
; The self-update helper copy lives next to the data, not here; only stray files are removed.
Type: files; Name: "{app}\anycenter.old.exe"

[Code]
// Remove the "start at login" entry AnyCenter may have written (HKCU Run, value AnyCenter).
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'AnyCenter');
end;
