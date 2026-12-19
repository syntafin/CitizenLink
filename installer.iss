#ifndef AppVersion
  #define AppVersion "0.3.0"
#endif

[Setup]
AppName=Star Citizen Presence
AppVersion={#AppVersion}
AppPublisher=syntafin
AppPublisherURL=https://github.com/syntafin/starcitizen-rpc
DefaultDirName={localappdata}\Programs\StarCitizenPresence
DefaultGroupName=Star Citizen Presence
SetupIconFile=images\app_icon.ico
UninstallDisplayIcon={app}\star-citizen-presence.exe
OutputDir=dist
OutputBaseFilename=StarCitizenPresence-Setup
Compression=lzma2
SolidCompression=yes
PrivilegesRequired=lowest

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"

[CustomMessages]
english.AutostartTask=Start with Windows (Autostart)
german.AutostartTask=Mit Windows starten (Autostart)
french.AutostartTask=Démarrer avec Windows (Démarrage automatique)
english.OptionsGroup=Options:
german.OptionsGroup=Optionen:
french.OptionsGroup=Options :
english.LaunchAfterInstall=Launch Star Citizen Presence now
german.LaunchAfterInstall=Star Citizen Presence jetzt starten
french.LaunchAfterInstall=Lancer Star Citizen Presence maintenant

[Tasks]
Name: "autostart"; Description: "{cm:AutostartTask}"; GroupDescription: "{cm:OptionsGroup}"

[Files]
Source: "target\release\star-citizen-presence.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "config.toml"; DestDir: "{app}"; Flags: onlyifdoesntexist

[Icons]
Name: "{group}\Star Citizen Presence"; Filename: "{app}\star-citizen-presence.exe"; WorkingDir: "{app}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "StarCitizenPresence"; ValueData: """{app}\star-citizen-presence.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\star-citizen-presence.exe"; Description: "{cm:LaunchAfterInstall}"; Flags: nowait postinstall skipifsilent
