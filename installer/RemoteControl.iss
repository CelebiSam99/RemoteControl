; Inno Setup 6 betiği. Yönetici izni gerektirmez (kullanıcı başına kurulum).
#define AppName "RemoteControl"
#define AppVersion "0.1.0"

[Setup]
AppId={{6F1B7C1E-5D43-4F67-9B0E-2A7C3B8D1A11}
AppName={#AppName}
AppVersion={#AppVersion}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=RemoteControl-Setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
UninstallDisplayIcon={app}\RemoteControl.exe

[Languages]
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"

[Tasks]
Name: "desktopicon"; Description: "Masaüstü kısayolu oluştur"; Flags: unchecked
; Otomatik başlatma varsayılan olarak KAPALIDIR; yalnızca kullanıcı işaretlerse eklenir.
Name: "autostart"; Description: "Windows açılışında otomatik başlat"; Flags: unchecked

[Files]
Source: "..\dist\RemoteControl.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\RemoteControl"; Filename: "{app}\RemoteControl.exe"
Name: "{autodesktop}\RemoteControl"; Filename: "{app}\RemoteControl.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "RemoteControl"; ValueData: """{app}\RemoteControl.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\RemoteControl.exe"; Description: "RemoteControl'ü başlat"; Flags: nowait postinstall skipifsilent
