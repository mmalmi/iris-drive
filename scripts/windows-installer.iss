#define AppVersion GetEnv("IRIS_DRIVE_RELEASE_VERSION")
#define SourceDir GetEnv("IRIS_DRIVE_WINDOWS_PUBLISH_DIR")
#define OutputDir GetEnv("IRIS_DRIVE_WINDOWS_INSTALLER_OUTPUT_DIR")
#define OutputBaseName GetEnv("IRIS_DRIVE_WINDOWS_INSTALLER_BASENAME")
#define ProjectRoot GetEnv("IRIS_DRIVE_PROJECT_ROOT")

[Setup]
AppId={{7EB7D560-CFAE-4D0F-9F07-4095C078D7CC}
AppName=Iris Drive
AppVersion={#AppVersion}
AppPublisher=Iris
DefaultDirName={localappdata}\Programs\Iris Drive
DefaultGroupName=Iris Drive
DisableProgramGroupPage=yes
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
PrivilegesRequired=lowest
SetupIconFile={#ProjectRoot}\windows\IrisDrive.ico
UninstallDisplayIcon={app}\IrisDrive.exe

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Iris Drive"; Filename: "{app}\IrisDrive.exe"; IconFilename: "{app}\IrisDrive.ico"
Name: "{autodesktop}\Iris Drive"; Filename: "{app}\IrisDrive.exe"; IconFilename: "{app}\IrisDrive.ico"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Registry]
Root: HKCU; Subkey: "Software\Classes\iris-drive"; ValueType: string; ValueName: ""; ValueData: "URL:Iris Drive Protocol"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\iris-drive"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\iris-drive\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\IrisDrive.exe,0"
Root: HKCU; Subkey: "Software\Classes\iris-drive\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\IrisDrive.exe"" ""%1"""

[Run]
Filename: "{app}\IrisDrive.exe"; Description: "Launch Iris Drive"; Flags: nowait postinstall skipifsilent
