; BrightIdea installer for Windows (Inno Setup 6).
; Built by .github/workflows/release.yml:  ISCC /DAppVersion=1.2.3 packaging\brightidea.iss
; Installs for the current user (no administrator needed), so "Hjálp › Leita að uppfærslum"
; can run it silently; it then opens BrightIdea again.

#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif

[Setup]
AppId={{B7E1D2A4-5C3F-4E8A-9B21-6F0A7C3D9E11}
AppName=BrightIdea
AppVersion={#AppVersion}
AppVerName=BrightIdea {#AppVersion}
AppPublisher=Kontor
DefaultDirName={autopf}\BrightIdea
DefaultGroupName=BrightIdea
DisableProgramGroupPage=yes
OutputDir=Output
OutputBaseFilename=BrightIdea-Setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\brightidea.exe
UninstallDisplayName=BrightIdea

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Flýtileið á skjáborðinu"; GroupDescription: "Flýtileiðir:"; Flags: unchecked

[Files]
Source: "..\target\release\brightidea.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\BrightIdea"; Filename: "{app}\brightidea.exe"
Name: "{autodesktop}\BrightIdea"; Filename: "{app}\brightidea.exe"; Tasks: desktopicon

[Run]
; Also runs after a silent update, so BrightIdea opens again.
Filename: "{app}\brightidea.exe"; Description: "Opna BrightIdea"; Flags: nowait postinstall
