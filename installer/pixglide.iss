; =============================================================================
; PixGlide (Rust / Win32 / Direct2D 1.3) - Inno Setup 7 Installer Script
; =============================================================================
; Supports:
;   - Interactive Per-User (non-admin, default) OR All-Users (admin UAC) install
;   - Modern Windows 10/11 Fluent HiDPI wizard (dynamic Dark/Light in Inno 7)
;   - Optional Desktop & Start Menu shortcuts
;   - Optional Windows File Associations (Default Apps / Capabilities) &
;     Explorer "Open with" menu integration for all 15 supported image formats
;   - Dedicated installer identity for PixGlide
;   - Safe upgrade (auto-closes running PixGlide.exe) & clean uninstall
;
; Build directly:
;   "C:\Program Files\Inno Setup 7\ISCC.exe" installer\pixglide.iss
; Or run:
;   powershell -ExecutionPolicy Bypass -File scripts\stage_release.ps1
; =============================================================================

#ifndef MyAppName
  #define MyAppName "PixGlide"
#endif
#ifndef MyAppVersion
  #define MyAppVersion "2.0.0"
#endif
#ifndef MyAppPublisher
  #define MyAppPublisher "PixGlide"
#endif
#ifndef MyAppDescription
  #define MyAppDescription "Ultra-lightweight native image viewer."
#endif
#ifndef MyAppExeName
  #define MyAppExeName "PixGlide.exe"
#endif
#ifndef MyAppProgId
  #define MyAppProgId "PixGlide.Image"
#endif
#ifndef SourceDistDir
  #define SourceDistDir "..\dist\PixGlide"
#endif
#ifndef OutputDirPath
  #define OutputDirPath "..\dist"
#endif
#ifndef AppIconPath
  #define AppIconPath "..\assets\pixglide.ico"
#endif

[Setup]
AppId={{675D81E8-BFFA-427E-8AFE-2CBCE1ADA63A}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription={#MyAppName} Setup
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}.0

; Install mode: always ask on startup (Current User without UAC vs All Users with UAC).
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
UsePreviousPrivileges=no

; Automatic install directory:
;   - Per-User  -> %LOCALAPPDATA%\Programs\PixGlide
;   - All-Users -> C:\Program Files\PixGlide
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
UsePreviousTasks=yes

; 64-bit native Windows deployment
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0

; Output & strong LZMA2 compression
OutputDir={#OutputDirPath}
OutputBaseFilename={#MyAppName}-Setup-{#MyAppVersion}
SetupIconFile={#AppIconPath}
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/ultra64
SolidCompression=yes

; Modern Windows 10/11 HiDPI Wizard (dynamic Light/Dark theme in Inno Setup 7)
WizardStyle=modern dynamic

; Safe upgrade & Explorer shell refresh
CloseApplications=yes
CloseApplicationsFilter=*.exe
RestartApplications=no
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "startmenuicon"; Description: "Create a &Start Menu shortcut"; GroupDescription: "Shortcuts:"
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "associate"; Description: "Show {#MyAppName} in &Open with for all supported image types (keeps current defaults)"; GroupDescription: "Windows integration:"

[Files]
Source: "{#SourceDistDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "{#MyAppDescription}"; Tasks: startmenuicon
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "{#MyAppDescription}"; Tasks: desktopicon

; =============================================================================
; Windows Shell Integration Registry Macro
; Uses HKA so Per-User writes to HKCU and All-Users writes to HKLM cleanly.
; Matches crates/pixglide-win32/src/file_assoc.rs ProgId, Type Name, and Applications schema 1:1.
; =============================================================================
#define RegisterImageFormat(str Ext, str KeySuffix, str TypeName) \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '"; ValueType: string; ValueName: ""; ValueData: "' + TypeName + '"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "' + TypeName + '"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "' + MyAppName + '"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\Application"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\' + MyAppExeName + ',0"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\' + MyAppExeName + ',0"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\shell\open"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "' + MyAppName + '"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\' + MyAppExeName + ',0"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\' + MyAppExeName + '"" ""%1"""; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + Ext + '\OpenWithProgids"; ValueType: string; ValueName: "' + MyAppProgId + '.' + KeySuffix + '"; ValueData: ""; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\' + MyAppName + '\Capabilities\FileAssociations"; ValueType: string; ValueName: "' + Ext + '"; ValueData: "' + MyAppProgId + '.' + KeySuffix + '"; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\Applications\' + MyAppExeName + '\SupportedTypes"; ValueType: string; ValueName: "' + Ext + '"; ValueData: ""; Tasks: associate'

[Registry]
; Default Apps Capabilities & RegisteredApplications
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#MyAppName}"; Tasks: associate
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "{#MyAppDescription}"; Tasks: associate
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#MyAppExeName},0"; Tasks: associate
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: "Software\{#MyAppName}\Capabilities"; Tasks: associate

; Explorer "Open with" Applications\PixGlide.exe registration
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#MyAppName}"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\Application"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#MyAppExeName},0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName},0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#MyAppExeName},0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: associate

; Per-format registrations (15 supported image formats)
#emit RegisterImageFormat(".jpg",  "jpg",  "JPG Image")
#emit RegisterImageFormat(".jpeg", "jpeg", "JPEG Image")
#emit RegisterImageFormat(".jfif", "jfif", "JFIF Image")
#emit RegisterImageFormat(".png",  "png",  "PNG Image")
#emit RegisterImageFormat(".webp", "webp", "WebP Image")
#emit RegisterImageFormat(".avif", "avif", "AVIF Image")
#emit RegisterImageFormat(".jxl",  "jxl",  "JPEG XL Image")
#emit RegisterImageFormat(".svg",  "svg",  "SVG Vector Image")
#emit RegisterImageFormat(".bmp",  "bmp",  "BMP Image")
#emit RegisterImageFormat(".tif",  "tif",  "TIF Image")
#emit RegisterImageFormat(".tiff", "tiff", "TIFF Image")
#emit RegisterImageFormat(".gif",  "gif",  "GIF Image")
#emit RegisterImageFormat(".ico",  "ico",  "ICO Icon")
#emit RegisterImageFormat(".heic", "heic", "HEIC Image")
#emit RegisterImageFormat(".heif", "heif", "HEIF Image")

[Run]
Filename: "{code:DefaultAppsUri}"; Description: "Open Windows Default Apps to choose your default photo viewer"; Tasks: associate; Flags: shellexec postinstall unchecked skipifsilent nowait
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
function SupportsAppPage: Boolean;
var
  Version: TWindowsVersion;
  Revision: Cardinal;
begin
  GetWindowsVersionEx(Version);
  Result := Version.Build >= 22631;
  if (Version.Build = 22000) or (Version.Build = 22621) then
    if RegQueryDWordValue(HKLM, 'SOFTWARE\Microsoft\Windows NT\CurrentVersion', 'UBR', Revision) then
      Result := ((Version.Build = 22000) and (Revision >= 1817)) or
                ((Version.Build = 22621) and (Revision >= 1555));
end;

function DefaultAppsUri(Param: String): String;
begin
  Result := 'ms-settings:defaultapps';
  if SupportsAppPage then
  begin
    if IsAdminInstallMode then
      Result := Result + '?registeredAppMachine={#MyAppName}'
    else
      Result := Result + '?registeredAppUser={#MyAppName}';
  end;
end;

// Settings can register a copy after installation. Only remove handlers
// owned by this executable in the selected installation scope.
procedure RemoveRegistration;
var
  Exts: TArrayOfString;
  Ext, ProgId, Command, Expected, Key, RegisteredPath: String;
  I: Integer;
begin
  Expected := ExpandConstant('"{app}\{#MyAppExeName}" "%1"');
  Key := 'Software\Classes\Applications\{#MyAppExeName}';
  if not RegQueryStringValue(HKA, Key + '\shell\open\command', '', Command) or
     (CompareText(Command, Expected) <> 0) then
    Exit;

  if RegQueryStringValue(HKA, 'Software\RegisteredApplications', '{#MyAppName}', RegisteredPath) and
     (CompareText(RegisteredPath, 'Software\{#MyAppName}\Capabilities') = 0) then
    RegDeleteValue(HKA, 'Software\RegisteredApplications', '{#MyAppName}');

  Exts := StringSplit('.jpg,.jpeg,.jfif,.png,.webp,.avif,.jxl,.svg,.bmp,.tif,.tiff,.gif,.ico,.heic,.heif', [','], stExcludeEmpty);
  for I := 0 to GetArrayLength(Exts) - 1 do
  begin
    Ext := Exts[I];
    ProgId := '{#MyAppProgId}.' + Copy(Ext, 2, Length(Ext) - 1);
    Key := 'Software\Classes\' + ProgId;
    if RegQueryStringValue(HKA, Key + '\shell\open\command', '', Command) and
       (CompareText(Command, Expected) = 0) then
    begin
      RegDeleteValue(HKA, 'Software\Classes\' + Ext + '\OpenWithProgids', ProgId);
      RegDeleteKeyIncludingSubkeys(HKA, Key);
    end;
  end;
  RegDeleteKeyIncludingSubkeys(HKA, 'Software\{#MyAppName}\Capabilities');
  RegDeleteKeyIncludingSubkeys(HKA, 'Software\Classes\Applications\{#MyAppExeName}');
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    if not WizardIsTaskSelected('associate') then
      RemoveRegistration;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RemoveRegistration;
end;
