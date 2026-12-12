[Setup]
AppId=FelipeDanielH.Gitstore
AppName=Gitstore
AppVersion={#AppVersion}
AppPublisher=FelipeDanielH
AppPublisherURL=https://github.com/FelipeDanielH/gitstore
DefaultDirName={localappdata}\Programs\Gitstore
DefaultGroupName=Gitstore
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
MinVersion=10.0
WizardStyle=modern
SetupIconFile=..\..\assets\gitstore.ico
UninstallDisplayIcon={app}\gitstore.exe
OutputDir=..\..\dist
OutputBaseFilename=Gitstore-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\..\target\release\gitstore.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Gitstore"; Filename: "{app}\gitstore.exe"
Name: "{userdesktop}\Gitstore"; Filename: "{app}\gitstore.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\gitstore.exe"; Description: "{cm:LaunchProgram,Gitstore}"; Flags: nowait postinstall skipifsilent
