; =============================================================================
; Viewra (C++20 / Win32 / Direct2D 1.3) - Inno Setup 7 Installer Script
; =============================================================================
; Supports:
;   - Interactive Per-User (non-admin, default) OR All-Users (admin UAC) install
;   - Modern Windows 10/11 Fluent HiDPI wizard (dynamic Dark/Light in Inno 7)
;   - Optional Desktop & Start Menu shortcuts
;   - Optional Windows File Associations (Default Apps / Capabilities) &
;     Explorer "Open with" menu integration for all 25 supported image formats
;   - In-place upgrade compatible with earlier Viewra releases (shared AppId)
;   - Safe upgrade (auto-closes running Viewra.exe) & clean uninstall
;
; Build directly:
;   "C:\Program Files\Inno Setup 7\ISCC.exe" installer\viewra.iss
; Or run:
;   stage_release.bat
; =============================================================================

#ifndef MyAppName
  #define MyAppName "Viewra"
#endif
#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif
#ifndef MyAppPublisher
  #define MyAppPublisher "Viewra"
#endif
#ifndef MyAppDescription
  #define MyAppDescription "Ultra-lightweight native image viewer."
#endif
#ifndef MyAppExeName
  #define MyAppExeName "Viewra.exe"
#endif
#ifndef MyAppProgId
  #define MyAppProgId "Viewra.Image"
#endif
#ifndef SourceDistDir
  #define SourceDistDir "..\dist\Viewra"
#endif
#ifndef OutputDirPath
  #define OutputDirPath "..\dist"
#endif
#ifndef AppIconPath
  #define AppIconPath "..\assets\viewra.ico"
#endif

[Setup]
AppId={{8D4F6C2A-9B3E-4E71-A2C5-6E1F8A3B9D40}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
VersionInfoVersion={#MyAppVersion}.0
VersionInfoDescription={#MyAppName} Setup
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}.0

; Install mode: always ask on startup (Current User without UAC vs All Users with UAC).
; UsePreviousPrivileges=no prevents an existing HKLM/HKCU install from silently skipping
; the "Select Setup Install Mode" dialog and forcing UAC immediately on launch.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
UsePreviousPrivileges=no

; Automatic install directory:
;   - Per-User  -> %LOCALAPPDATA%\Programs\Viewra
;   - All-Users -> C:\Program Files\Viewra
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
Name: "associate"; Description: "Register &File Associations && Windows Default Apps (25 image formats)"; GroupDescription: "Windows Integration:"
Name: "openwith"; Description: "Add {#MyAppName} to Explorer '&Open with' menu"; GroupDescription: "Windows Integration:"

[Files]
Source: "{#SourceDistDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "{#MyAppDescription}"; Tasks: startmenuicon
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Comment: "{#MyAppDescription}"; Tasks: desktopicon

; =============================================================================
; Windows Shell Integration Registry Macro
; Uses HKA so Per-User writes to HKCU and All-Users writes to HKLM cleanly.
; Matches src/win32/file_assoc.cpp ProgId, Type Name, and Applications schema 1:1.
; =============================================================================
#define RegisterImageFormat(str Ext, str KeySuffix, str TypeName) \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '"; ValueType: string; ValueName: ""; ValueData: "' + TypeName + '"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "' + TypeName + '"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "' + MyAppName + '"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\Application"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\' + MyAppExeName + ',0"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\' + MyAppExeName + ',0"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\shell\open"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "' + MyAppName + '"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\' + MyAppExeName + ',0"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + MyAppProgId + '.' + KeySuffix + '\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\' + MyAppExeName + '"" ""%1"""; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + Ext + '"; ValueType: string; ValueName: ""; ValueData: "' + MyAppProgId + '.' + KeySuffix + '"; Flags: createvalueifdoesntexist; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + Ext + '\OpenWithProgids"; ValueType: string; ValueName: "' + MyAppProgId + '.' + KeySuffix + '"; ValueData: ""; Flags: uninsdeletevalue; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\' + MyAppName + '\Capabilities\FileAssociations"; ValueType: string; ValueName: "' + Ext + '"; ValueData: "' + MyAppProgId + '.' + KeySuffix + '"; Flags: uninsdeletekey; Tasks: associate' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\Applications\' + MyAppExeName + '\SupportedTypes"; ValueType: string; ValueName: "' + Ext + '"; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\' + Ext + '\OpenWithList\' + MyAppExeName + '"; ValueType: string; ValueName: ""; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith'

[Registry]
; Default Apps Capabilities & RegisteredApplications
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "{#MyAppDescription}"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#MyAppExeName},0"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: "Software\{#MyAppName}\Capabilities"; Flags: uninsdeletevalue; Tasks: associate

; Explorer "Open with" Applications\Viewra.exe registration
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\Application"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#MyAppExeName},0"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName},0"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#MyAppExeName},0"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Flags: uninsdeletekey; Tasks: openwith

; Per-format registrations (25 supported image formats)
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
#emit RegisterImageFormat(".dng",  "dng",  "DNG RAW Image")
#emit RegisterImageFormat(".cr2",  "cr2",  "Canon CR2 RAW Image")
#emit RegisterImageFormat(".cr3",  "cr3",  "Canon CR3 RAW Image")
#emit RegisterImageFormat(".nef",  "nef",  "Nikon NEF RAW Image")
#emit RegisterImageFormat(".arw",  "arw",  "Sony ARW RAW Image")
#emit RegisterImageFormat(".raf",  "raf",  "Fujifilm RAF RAW Image")
#emit RegisterImageFormat(".orf",  "orf",  "Olympus ORF RAW Image")
#emit RegisterImageFormat(".rw2",  "rw2",  "Panasonic RW2 RAW Image")
#emit RegisterImageFormat(".pef",  "pef",  "Pentax PEF RAW Image")
#emit RegisterImageFormat(".srw",  "srw",  "Samsung SRW RAW Image")

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
// Clean up any per-user HKCU shell associations created inside Viewra's Settings dialog
// if they still point to this uninstalled executable path, so Explorer has no dead entries.
procedure CleanupStaleUserShellEntries();
var
  Exts: array[0..24] of string;
  I: Integer;
  Ext, Suffix, ProgId, Cmd, ExpectedExe, CurDefault: string;
begin
  Exts[0]  := '.jpg';  Exts[1]  := '.jpeg'; Exts[2]  := '.jfif'; Exts[3]  := '.png';
  Exts[4]  := '.webp'; Exts[5]  := '.avif'; Exts[6]  := '.jxl';  Exts[7]  := '.svg';
  Exts[8]  := '.bmp';  Exts[9]  := '.tif';  Exts[10] := '.tiff'; Exts[11] := '.gif';
  Exts[12] := '.ico';  Exts[13] := '.heic'; Exts[14] := '.heif'; Exts[15] := '.dng';
  Exts[16] := '.cr2';  Exts[17] := '.cr3';  Exts[18] := '.nef';  Exts[19] := '.arw';
  Exts[20] := '.raf';  Exts[21] := '.orf';  Exts[22] := '.rw2';  Exts[23] := '.pef';
  Exts[24] := '.srw';

  ExpectedExe := AnsiLowercase(ExpandConstant('{app}\{#MyAppExeName}'));

  if RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\Applications\{#MyAppExeName}\shell\open\command', '', Cmd) then
  begin
    if Pos(ExpectedExe, AnsiLowercase(Cmd)) > 0 then
    begin
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\Applications\{#MyAppExeName}');
      for I := 0 to GetArrayLength(Exts) - 1 do
        RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\' + Exts[I] + '\OpenWithList\{#MyAppExeName}');
    end;
  end;

  for I := 0 to GetArrayLength(Exts) - 1 do
  begin
    Ext := Exts[I];
    Suffix := Copy(Ext, 2, Length(Ext) - 1);
    ProgId := '{#MyAppProgId}.' + Suffix;
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + Ext, '', CurDefault) then
    begin
      if CompareText(CurDefault, ProgId) = 0 then
        RegDeleteValue(HKEY_CURRENT_USER, 'Software\Classes\' + Ext, '');
    end;
    if IsAdminInstallMode then
    begin
      if RegQueryStringValue(HKEY_LOCAL_MACHINE, 'Software\Classes\' + Ext, '', CurDefault) then
      begin
        if CompareText(CurDefault, ProgId) = 0 then
          RegDeleteValue(HKEY_LOCAL_MACHINE, 'Software\Classes\' + Ext, '');
      end;
    end;
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + ProgId + '\shell\open\command', '', Cmd) then
    begin
      if Pos(ExpectedExe, AnsiLowercase(Cmd)) > 0 then
      begin
        RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\' + ProgId);
        RegDeleteValue(HKEY_CURRENT_USER, 'Software\Classes\' + Ext + '\OpenWithProgids', ProgId);
      end;
    end;
  end;

  if RegQueryStringValue(HKEY_CURRENT_USER, 'Software\{#MyAppName}\Capabilities', 'ApplicationIcon', Cmd) then
  begin
    if Pos(ExpectedExe, AnsiLowercase(Cmd)) > 0 then
    begin
      RegDeleteValue(HKEY_CURRENT_USER, 'Software\RegisteredApplications', '{#MyAppName}');
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\{#MyAppName}\Capabilities');
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    CleanupStaleUserShellEntries();
end;
