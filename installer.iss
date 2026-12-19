#ifndef AppVersion
  #define AppVersion "0.3.0"
#endif

[Setup]
; Keep AppId identical to the legacy implicit AppId ("Star Citizen Presence") so upgrades replace the old entry cleanly.
AppId=Star Citizen Presence
AppName=CitizenLink
AppVersion={#AppVersion}
AppPublisher=syntafin
AppPublisherURL=https://github.com/syntafin/CitizenLink
DefaultDirName={localappdata}\Programs\CitizenLink
DefaultGroupName=CitizenLink
SetupIconFile=images\app_icon.ico
UninstallDisplayIcon={app}\citizenlink.exe
OutputDir=dist
OutputBaseFilename=CitizenLink-Setup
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
english.LaunchAfterInstall=Launch CitizenLink now
german.LaunchAfterInstall=CitizenLink jetzt starten
french.LaunchAfterInstall=Lancer CitizenLink maintenant

[Tasks]
Name: "autostart"; Description: "{cm:AutostartTask}"; GroupDescription: "{cm:OptionsGroup}"

[InstallDelete]
Type: files; Name: "{app}\star-citizen-presence.exe"
Type: files; Name: "{group}\Star Citizen Presence.lnk"

[Files]
Source: "target\release\citizenlink.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "config.toml"; DestDir: "{app}"; Flags: onlyifdoesntexist

[Icons]
Name: "{group}\CitizenLink"; Filename: "{app}\citizenlink.exe"; WorkingDir: "{app}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "StarCitizenPresence"; Flags: deletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "CitizenLink"; ValueData: """{app}\citizenlink.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\citizenlink.exe"; Description: "{cm:LaunchAfterInstall}"; Flags: nowait postinstall skipifsilent
