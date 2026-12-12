#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef BinaryPath
  #define BinaryPath "..\target\release\rustseek.exe"
#endif

[Setup]
AppId={{8E9B3C4A-4D2F-4B1E-9A7C-6F5D2E1A0B9C}
AppName=Rustseek
AppVersion={#AppVersion}
AppVerName=Rustseek {#AppVersion}
AppPublisher=cutbypham
AppPublisherURL=https://github.com/cutbypham/rustseek
AppSupportURL=https://github.com/cutbypham/rustseek/issues
DefaultDirName={localappdata}\Programs\Rustseek
DefaultGroupName=Rustseek
AllowNoIcons=yes
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=rustseek-setup-v{#AppVersion}-x86_64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\logo.ico
UninstallDisplayIcon={app}\rustseek.exe
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Rustseek"; Filename: "{app}\rustseek.exe"
Name: "{group}\Uninstall Rustseek"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Rustseek"; Filename: "{app}\rustseek.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\rustseek.exe"; Description: "{cm:LaunchProgram,Rustseek}"; Flags: nowait postinstall
