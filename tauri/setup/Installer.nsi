Unicode true
RequestExecutionLevel admin
ManifestSupportedOS all
Name "zapretGUI 3"
!define VERSION "3.0.1"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Zalphex.zapretGUI.Tauri3"
!define MARK ".zapretGUI-3.install"
!define MUTEX "Local\Zalphex.ZapretGUI.Tauri3"
!ifndef BUILD_DIR
  !define BUILD_DIR "..\src-tauri\target\release"
!endif
OutFile "..\dist\zapretGUI-${VERSION}-setup-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\zapretGUI 3"
InstallDirRegKey HKLM "${KEY}" "InstallLocation"
SetCompressor /SOLID lzma
ShowInstDetails nevershow
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1049 "ProductName" "zapretgui"
VIAddVersionKey /LANG=1049 "FileDescription" "Установщик zapretGUI 3 для Windows x64"
VIAddVersionKey /LANG=1049 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "LegalCopyright" "zalphex"
!include MUI2.nsh
!include nsDialogs.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include x64.nsh
!include WinVer.nsh
!define MUI_ICON "..\src-tauri\icons\app.ico"
!define MUI_UNICON "..\src-tauri\icons\app.ico"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION OpenPanel
!define MUI_FINISHPAGE_RUN_TEXT "Открыть zapretGUI 3"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!define MUI_WELCOMEPAGE_TITLE "Установка zapretGUI 3"
!define MUI_WELCOMEPAGE_TEXT "Панель для zapret и TG WS Proxy.$\r$\n$\r$\nВыбери папку для всей установки. Программа, компоненты и данные будут храниться вместе."
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipLegacyPage
!insertmacro MUI_PAGE_WELCOME
Page custom ChooseFolder AcceptFolder
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipLegacyPage
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "Будет удалена программа zapretGUI 3. Списки, компоненты и настройки сохранятся в папке zapretGUI-data рядом с ней."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"
Var DirEdit
Var Standalone
Var FromPanel
Var Legacy
Var LoginBox
Var StartAtLogin
Var Previous3
Function SkipLegacyPage
  StrCmp $Legacy 1 0 +2
  Abort
FunctionEnd
Function OpenPanel
  ExecWait '"$PLUGINSDIR\panel-setup.exe" --open-panel "$INSTDIR"'
FunctionEnd
Function ChooseFolder
  !insertmacro MUI_HEADER_TEXT "Папка установки" "Здесь будут находиться все файлы zapretGUI 3."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 4u 100% 34u "Укажи папку для приложения. Вложенная папка zapretGUI-data будет хранить zapret, TG WS Proxy, списки, настройки, журнал и кеш WebView2."
  Pop $0
  ${NSD_CreateText} 0 46u 75% 14u "$INSTDIR"
  Pop $DirEdit
  ${NSD_CreateButton} 77% 45u 23% 16u "Обзор…"
  Pop $0
  ${NSD_OnClick} $0 Browse
  ${If} $Legacy == 1
    ${NSD_CreateLabel} 0 74u 100% 36u "Переход с 2.x. Панель перенесёт установленные компоненты, списки, профиль и ключ Telegram. Старая папка сохранится."
    Pop $0
  ${ElseIf} $FromPanel == ""
  ${AndIf} $Standalone != 1
    ${NSD_CreateCheckbox} 0 74u 100% 16u "Запускать панель при входе в Windows (для новой установки)"
    Pop $LoginBox
    ${NSD_SetState} $LoginBox $StartAtLogin
  ${EndIf}
  nsDialogs::Show
FunctionEnd
Function Browse
  Pop $0
  ${NSD_GetText} $DirEdit $1
  nsDialogs::SelectFolderDialog "Выбери папку zapretGUI 3" "$1"
  Pop $0
  ${If} $0 != "error"
    ${NSD_SetText} $DirEdit "$0"
  ${EndIf}
FunctionEnd
Function AcceptFolder
  ${NSD_GetText} $DirEdit $INSTDIR
  ${If} $LoginBox != ""
    ${NSD_GetState} $LoginBox $StartAtLogin
  ${EndIf}
  Call ValidateDestination
FunctionEnd
Function ValidateDestination
  ${If} $INSTDIR == ""
    Goto invalid
  ${EndIf}
  ${GetRoot} "$INSTDIR" $R1
  ${If} $R1 == ""
    Goto invalid
  ${EndIf}
  System::Call 'kernel32::GetFullPathNameW(w "$INSTDIR", i ${NSIS_MAX_STRLEN}, w .r0, p 0) i .r2'
  ${If} $2 == 0
  ${OrIf} $2 >= ${NSIS_MAX_STRLEN}
  ${OrIf} $0 == "$R1\"
  ${OrIf} $0 == "$R1"
    Goto invalid
  ${EndIf}
  StrCpy $INSTDIR "$0"
  IfFileExists "$INSTDIR\${MARK}" done
  IfFileExists "$INSTDIR\zapretGUI.exe" invalid
  IfFileExists "$INSTDIR\WebView2Loader.dll" invalid
  IfFileExists "$INSTDIR\Uninstall-zapretGUI.exe" invalid
  IfFileExists "$INSTDIR\zapretGUI-data\*.*" invalid
  Goto done
  invalid:
    IfSilent +2
    MessageBox MB_ICONSTOP "Выбери отдельную папку: в указанном месте уже есть файлы другой установки или указан корень диска."
    SetErrorLevel 87
    Abort
  done:
FunctionEnd
!macro CheckRunning wait
  StrCpy $1 ${wait}
  loop_check:
    System::Call 'kernel32::OpenMutexW(i 0x100000,i 0,w "${MUTEX}")p.r0'
    ${If} $0 != 0
      System::Call 'kernel32::CloseHandle(p r0)'
      ${If} $1 > 0
        IntOp $1 $1 - 1
        Sleep 250
        Goto loop_check
      ${EndIf}
      IfSilent +2
      MessageBox MB_ICONINFORMATION "Для продолжения выбери «Выход» в меню zapretGUI 3 в трее."
      SetErrorLevel 1618
      Abort
    ${EndIf}
!macroend
Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP "Нужна Windows x64 на Intel или AMD." /SD IDOK
    Abort
  ${EndIf}
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "Нужна Windows 10 или новее." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  StrCpy $StartAtLogin ${BST_CHECKED}
  ReadRegStr $Previous3 HKLM "${KEY}" "InstallLocation"
  ${If} $Previous3 != ""
    ${GetOptions} $CMDLINE "/D=" $0
    IfErrors 0 +3
    IfFileExists "$Previous3\${MARK}" 0 +2
    StrCpy $INSTDIR "$Previous3"
  ${EndIf}
  IfSilent 0 normal_setup
  StrCmp $EXEDIR "$PROGRAMFILES64\zapretgui\Desktop" 0 normal_setup
  StrCpy $1 $EXEFILE 7
  StrCmp $1 "update-" 0 normal_setup
  StrLen $1 $EXEFILE
  StrCmp $1 43 0 normal_setup
    StrCpy $Legacy 1
    SetSilent normal
    SetAutoClose true
  normal_setup:
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/PORTABLE" $1
  IfErrors +2
  StrCpy $Standalone 1
  ClearErrors
  ${GetOptions} $0 "/FROMPANEL" $1
  IfErrors +2
  StrCpy $FromPanel 60
  !insertmacro CheckRunning $FromPanel
FunctionEnd
Function un.onInit
  SetRegView 64
  !insertmacro CheckRunning 0
FunctionEnd
!macro SetupHelper
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "/oname=panel-setup.exe" "${BUILD_DIR}\zapretgui.exe"
!if /FileExists "${BUILD_DIR}\WebView2Loader.dll"
  File "${BUILD_DIR}\WebView2Loader.dll"
!endif
!if /FileExists "${BUILD_DIR}\libgcc_s_seh-1.dll"
  File "${BUILD_DIR}\libgcc_s_seh-1.dll"
!endif
!if /FileExists "${BUILD_DIR}\libwinpthread-1.dll"
  File "${BUILD_DIR}\libwinpthread-1.dll"
!endif
!macroend
Section
  Call ValidateDestination
  IfFileExists "$INSTDIR\${MARK}" 0 +2
  StrCpy $StartAtLogin 0
  SetOutPath "$INSTDIR"
  SetOverwrite on
  ClearErrors
  File "/oname=zapretGUI.exe" "${BUILD_DIR}\zapretgui.exe"
!if /FileExists "${BUILD_DIR}\WebView2Loader.dll"
  File "${BUILD_DIR}\WebView2Loader.dll"
!endif
!if /FileExists "${BUILD_DIR}\libgcc_s_seh-1.dll"
  File "${BUILD_DIR}\libgcc_s_seh-1.dll"
!endif
!if /FileExists "${BUILD_DIR}\libwinpthread-1.dll"
  File "${BUILD_DIR}\libwinpthread-1.dll"
!endif
  CreateDirectory "$INSTDIR\zapretGUI-data"
  FileOpen $0 "$INSTDIR\${MARK}" w
  FileWrite $0 "Zalphex.zapretGUI.Tauri3"
  FileClose $0
  WriteUninstaller "$INSTDIR\Uninstall-zapretGUI.exe"
  IfErrors failed
  !insertmacro SetupHelper
  ${If} $Standalone != 1
    StrCpy $0 0
    ${If} $Legacy == 1
      StrCpy $0 -1
      ExecWait '"$PLUGINSDIR\panel-setup.exe" --migrate-v2 "$INSTDIR"' $0
    ${ElseIf} $StartAtLogin == ${BST_CHECKED}
    ${AndIf} $FromPanel == ""
    ${AndIfNot} ${Silent}
      StrCpy $0 -1
      ExecWait '"$PLUGINSDIR\panel-setup.exe" --enable-login "$INSTDIR"' $0
    ${EndIf}
    StrCmp $0 0 +3
      SetErrorLevel 1
      Abort "Не удалось завершить настройку zapretGUI."
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    CreateShortcut "$SMPROGRAMS\zapretGUI 3.lnk" "$INSTDIR\zapretGUI.exe"
    WriteRegStr HKLM "${KEY}" "DisplayName" "zapretGUI 3"
    WriteRegStr HKLM "${KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKLM "${KEY}" "Publisher" "zalphex"
    WriteRegStr HKLM "${KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "${KEY}" "DisplayIcon" "$INSTDIR\zapretGUI.exe"
    WriteRegStr HKLM "${KEY}" "UninstallString" '"$INSTDIR\Uninstall-zapretGUI.exe"'
    WriteRegDWORD HKLM "${KEY}" "NoModify" 1
    WriteRegDWORD HKLM "${KEY}" "NoRepair" 1
  ${EndIf}
  ${If} $Legacy == 1
    StrCpy $0 -1
    ExecWait '"$PLUGINSDIR\panel-setup.exe" --open-legacy-update "$INSTDIR"' $0
    StrCmp $0 0 +3
      SetErrorLevel 1
      Abort "Не удалось открыть новую панель."
    ; The immutable 2.1.3 updater relaunches WPF as soon as setup exits.
    StrCpy $1 0
    wait_ready:
      System::Call 'kernel32::OpenMutexW(i 0x100000,i 0,w "Local\Zalphex.zapretGUI.Upgrade2.Ready")p.r0'
      ${If} $0 != 0
        System::Call 'kernel32::CloseHandle(p r0)'
        Goto done
      ${EndIf}
      Sleep 250
      IntOp $1 $1 + 1
      IntCmp $1 480 timeout wait_ready timeout
    timeout:
      MessageBox MB_ICONSTOP "Новая панель не подтвердила запуск. Её можно открыть через меню «Пуск». Данные 2.x сохранены."
      SetErrorLevel 1
      Abort
  ${EndIf}
  Goto done
  failed:
    SetErrorLevel 1
    Abort "Не удалось записать файлы в выбранную папку."
  done:
SectionEnd
Section Uninstall
  IfFileExists "$INSTDIR\${MARK}" +3
    SetErrorLevel 1
    Abort
  ReadRegStr $0 HKLM "${KEY}" "InstallLocation"
  ${If} $0 == "$INSTDIR"
    !insertmacro SetupHelper
    StrCpy $1 -1
    ExecWait '"$PLUGINSDIR\panel-setup.exe" --remove-login "$INSTDIR"' $1
    StrCmp $1 0 +3
      SetErrorLevel 1
      Abort "Не удалось снять автозапуск."
    SetShellVarContext current
    Delete "$SMPROGRAMS\zapretGUI 3.lnk"
    DeleteRegKey HKLM "${KEY}"
  ${EndIf}
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Zalphex.zapretGUI.3"
  ${If} $0 == '"$INSTDIR\zapretGUI.exe" --login'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Zalphex.zapretGUI.3"
  ${EndIf}
  Delete "$INSTDIR\zapretGUI.exe"
!if /FileExists "${BUILD_DIR}\WebView2Loader.dll"
  Delete "$INSTDIR\WebView2Loader.dll"
!endif
!if /FileExists "${BUILD_DIR}\libgcc_s_seh-1.dll"
  Delete "$INSTDIR\libgcc_s_seh-1.dll"
!endif
!if /FileExists "${BUILD_DIR}\libwinpthread-1.dll"
  Delete "$INSTDIR\libwinpthread-1.dll"
!endif
  Delete "$INSTDIR\Uninstall-zapretGUI.exe"
  RMDir "$INSTDIR\zapretGUI-data"
  IfFileExists "$INSTDIR\zapretGUI-data\*.*" done
  Delete "$INSTDIR\${MARK}"
  RMDir "$INSTDIR"
  done:
SectionEnd

