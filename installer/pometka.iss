; Установщик Pometka (Inno Setup 6).
; Сборка: installer\build.ps1  (или ISCC /DAppVersion=0.1.0 installer\pometka.iss)

#ifndef AppVersion
  #define AppVersion "0.9.0"
#endif
#define AppName "Pometka"
#define AppExe "pometka.exe"
#ifndef BinDir
  #define BinDir "..\target\x86_64-pc-windows-gnu\release"
#endif

[Setup]
AppId={{A9027535-7215-4610-928F-5397E5A02B4D}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Vladimir Deynichenko
AppPublisherURL=https://github.com/vladimirdeynichenko/pometka
AppSupportURL=https://github.com/vladimirdeynichenko/pometka/issues
AppUpdatesURL=https://github.com/vladimirdeynichenko/pometka/releases
AppCopyright=© 2026 Vladimir Deynichenko
AppComments={cm:AppAbout}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; По умолчанию — для текущего пользователя, без прав администратора; можно выбрать «для всех».
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist
OutputBaseFilename=Pometka-{#AppVersion}-Setup
SetupIconFile=pometka.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
LicenseFile=..\LICENSE
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
; Первый язык — для систем не на русском и не на английском.
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
ru.AppAbout=Снимки экрана с выделением области и пометками.
en.AppAbout=Screenshots with area selection and annotations.
ru.TrayTask=Снимок по клавише Print Screen (фоновый значок в трее, запуск вместе с Windows)
en.TrayTask=Take screenshots with the Print Screen key (tray icon, starts with Windows)
ru.HotkeyTask=Горячая клавиша Ctrl+Alt+S для снимка экрана
en.HotkeyTask=Ctrl+Alt+S hotkey to take a screenshot
ru.CaptureShortcut=Снимок экрана
en.CaptureShortcut=Take screenshot
ru.OpenShortcut=Открыть картинку в Pometka
en.OpenShortcut=Open image in Pometka
ru.EditWith=Аннотировать в Pometka
en.EditWith=Annotate with Pometka
ru.ContextTask=Пункт «Аннотировать в Pometka» в контекстном меню картинок
en.ContextTask=Add "Annotate with Pometka" to the image context menu

[Tasks]
Name: "tray"; Description: "{cm:TrayTask}"
Name: "hotkey"; Description: "{cm:HotkeyTask}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "contextmenu"; Description: "{cm:ContextTask}"; Flags: unchecked

[Files]
Source: "{#BinDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; Ярлык снимка: с ним связана горячая клавиша (Windows читает её из ярлыков меню «Пуск»).
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "{cm:CaptureShortcut}"; Tasks: not hotkey
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "{cm:CaptureShortcut}"; HotKey: "ctrl+alt+s"; Tasks: hotkey
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "{cm:CaptureShortcut}"; Tasks: desktopicon

[Registry]
; Пункт контекстного меню для картинок (HKCU или HKLM — по выбранному режиму установки).
; Фоновый режим с Print Screen — автозапуск.
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Pometka"; ValueData: """{app}\{#AppExe}"" --tray"; Flags: uninsdeletevalue; Tasks: tray
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\image\shell\Pometka"; ValueType: string; ValueName: ""; ValueData: "{cm:EditWith}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\image\shell\Pometka"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"",0"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\image\shell\Pometka\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" -f ""%1"""; Tasks: contextmenu


[Run]
Filename: "{app}\{#AppExe}"; Parameters: "--tray"; Flags: nowait runasoriginaluser; Tasks: tray

[UninstallRun]
Filename: "{app}\{#AppExe}"; Parameters: "--quit-tray"; Flags: runhidden waituntilterminated; RunOnceId: "QuitTray"

[Code]
// Перед установкой поверх старой версии закрыть фоновый процесс, иначе exe занят.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  rc: Integer;
begin
  if FileExists(ExpandConstant('{app}\{#AppExe}')) then
  begin
    Exec(ExpandConstant('{app}\{#AppExe}'), '--quit-tray', '', SW_HIDE, ewWaitUntilTerminated, rc);
    Sleep(700);
  end;
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    Sleep(700);
end;
