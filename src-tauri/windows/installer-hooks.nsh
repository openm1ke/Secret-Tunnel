!include "LogicLib.nsh"

; Capture this here: inside a hook macro __FILEDIR__ is Tauri's generated directory.
!define ST_INSTALLER_HOOK_DIR "${__FILEDIR__}"
!ifndef ST_DRIVER_SOURCE
  !define ST_DRIVER_SOURCE "${ST_INSTALLER_HOOK_DIR}\..\resources\proxybridge\WinDivert64.sys"
!endif

Var ST_DriverIdentical

; WinDivert stays loaded after its last client exits. An identical signed driver
; needs no write, service stop, elevation or reboot. Compare contents, not dates
; or version strings: a damaged/different file must never be silently retained.
Function ST_CompareDriver
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  StrCpy $ST_DriverIdentical 0
  ClearErrors
  FileOpen $0 "$PLUGINSDIR\secret-tunnel-WinDivert64.sys" r
  IfErrors st_compare_done
  FileOpen $1 "$INSTDIR\tools\proxybridge\WinDivert64.sys" r
  IfErrors st_compare_close_source
  FileSeek $0 0 END $2
  FileSeek $1 0 END $3
  IfErrors st_compare_close_both
  StrCmp $2 $3 0 st_compare_close_both
  FileSeek $0 0 SET
  FileSeek $1 0 SET
  StrCpy $4 $2
  st_compare_byte:
    IntCmp $4 0 st_compare_equal
    FileReadByte $0 $2
    IfErrors st_compare_close_both
    FileReadByte $1 $3
    IfErrors st_compare_close_both
    StrCmp $2 $3 0 st_compare_close_both
    IntOp $4 $4 - 1
    Goto st_compare_byte
  st_compare_equal:
    StrCpy $ST_DriverIdentical 1
  st_compare_close_both:
    FileClose $1
  st_compare_close_source:
    FileClose $0
  st_compare_done:
    Pop $4
    Pop $3
    Pop $2
    Pop $1
    Pop $0
FunctionEnd

Function ST_EnsureDriver
  Push $0
  Push $1
  Call ST_CompareDriver
  ${If} $ST_DriverIdentical == 1
    DetailPrint "WinDivert64.sys: identical driver retained (no write required)."
    Goto st_driver_done
  ${EndIf}

  st_driver_copy:
    ; Unlike File / SetOverwrite try, failure is never treated as success.
    System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\secret-tunnel-WinDivert64.sys", w "$INSTDIR\tools\proxybridge\WinDivert64.sys", i 0) i.r0 ?e'
    Pop $1
    ${If} $0 <> 0
      Call ST_CompareDriver
      ${If} $ST_DriverIdentical == 1
        DetailPrint "WinDivert64.sys: driver installed and verified."
        Goto st_driver_done
      ${EndIf}
    ${EndIf}

    DetailPrint "Cannot install WinDivert64.sys (Windows error $1). Application files have not been replaced."
    StrCpy $0 "Windows could not replace WinDivert64.sys (error $1). Stop Secret Tunnel and close other packet capture tools, then retry. If the driver remains loaded, restart Windows and run this installer before starting Secret Tunnel. Application files have not been replaced."
    ${If} $LANGUAGE == 1049
      StrCpy $0 "Windows не может заменить WinDivert64.sys (ошибка $1). Остановите Secret Tunnel и закройте другие программы перехвата трафика, затем повторите. Если драйвер остаётся загруженным, перезагрузите Windows и запустите установщик до запуска Secret Tunnel. Файлы приложения ещё не заменены."
    ${EndIf}
    IfSilent st_driver_failed
    MessageBox MB_RETRYCANCEL|MB_ICONSTOP "$0" IDRETRY st_driver_copy
  st_driver_failed:
    SetErrorLevel 2
    Abort "$0"

  st_driver_done:
    Pop $1
    Pop $0
    ClearErrors
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  ; Tauri normally checks this AFTER the hook. Close the old app first so its
  ; adapted CLI sees parent EOF and releases the userspace DLLs as well.
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  InitPluginsDir
  File "/oname=$PLUGINSDIR\secret-tunnel-WinDivert64.sys" "${ST_DRIVER_SOURCE}"
  CreateDirectory "$INSTDIR\tools\proxybridge"
  Call ST_EnsureDriver
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ; Never queue deletion on reboot: a subsequent reinstall may reuse this
    ; exact path, and that queued deletion would remove its working driver.
    Delete "$INSTDIR\tools\proxybridge\WinDivert64.sys"
    RMDir "$INSTDIR\tools\proxybridge"
    RMDir "$INSTDIR\tools"
    RMDir "$INSTDIR"
    ClearErrors
  ${EndIf}
!macroend
