; The Windows installer (Inno Setup, which the GitHub Windows runner has): the packaged directory
; (`nsh package --target windows`) installed for the user who runs it, without asking for
; administrator rights, with a Start menu entry, an optional desktop one and an uninstaller.
;
;   iscc /DAppVersion=0.1.0 /DSourceDir=out\Remux /DOutputDir=dist windows\installer.iss

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef SourceDir
  #define SourceDir "..\out\Remux"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
; The installer's identity: an update finds the installed app by it, so it never changes.
AppId={{812C03F4-FF9A-4F6D-A48B-A649AA2E3293}
AppName=Remux
AppVersion={#AppVersion}
AppPublisher=Remux
AppPublisherURL=https://github.com/lostb1t/remux-client
DefaultDirName={autopf}\Remux
DefaultGroupName=Remux
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile={#SourceDir}\nsh\icon.ico
UninstallDisplayIcon={app}\Remux.exe
OutputDir={#OutputDir}
OutputBaseFilename=remux-windows
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Remux"; Filename: "{app}\Remux.exe"
Name: "{autodesktop}\Remux"; Filename: "{app}\Remux.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Remux.exe"; Description: "{cm:LaunchProgram,Remux}"; Flags: nowait postinstall skipifsilent
