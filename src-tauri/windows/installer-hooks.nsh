!include "LogicLib.nsh"

; Capture this here: inside a hook macro __FILEDIR__ is Tauri's generated directory.
!define ST_INSTALLER_HOOK_DIR "${__FILEDIR__}"
!ifndef ST_DRIVER_SOURCE
  !define ST_DRIVER_SOURCE "${ST_INSTALLER_HOOK_DIR}\..\resources\proxybridge\WinDivert64.sys"
!endif
!ifndef ST_GUARD_CONTROL_SOURCE
  !define ST_GUARD_CONTROL_SOURCE "${ST_INSTALLER_HOOK_DIR}\..\resources\proxybridge\guard-installer-control.exe"
!endif

Var ST_DriverIdentical
Var ST_DriverCompareTimedOut
!ifndef ST_DRIVER_COMPARE_BUDGET_MS
  !define ST_DRIVER_COMPARE_BUDGET_MS 5000
!endif

; Embed the helper in both installer and uninstaller. Never elevate a helper
; taken from the old, per-user-writable application directory.
!macro ST_GuardControlFunction functionName command
Function ${functionName}
  Push $0
  Push $1
  InitPluginsDir
  File "/oname=$PLUGINSDIR\secret-tunnel-guard-control.exe" "${ST_GUARD_CONTROL_SOURCE}"
  DetailPrint "Checking Secret Tunnel Guard (${command})..."
  nsExec::ExecToStack /TIMEOUT=50000 '"$PLUGINSDIR\secret-tunnel-guard-control.exe" ${command}'
  Pop $0
  Pop $1
  ${If} $0 != 0
    DetailPrint "Secret Tunnel Guard: ${command} failed ($0). $1"
    StrCpy $1 "Secret Tunnel Guard could not confirm the operation. Explicitly stop protection in Secret Tunnel before updating. For uninstall, confirm the administrator prompt. Application files have been retained; reopen Secret Tunnel to check protection and retry."
    ${If} $LANGUAGE == 1049
      StrCpy $1 "Не удалось подтвердить состояние службы защиты. Перед обновлением явно остановите защиту в Secret Tunnel. При удалении подтвердите запрос администратора. Файлы приложения сохранены: откройте Secret Tunnel, проверьте защиту и повторите."
    ${EndIf}
    IfSilent +2
    MessageBox MB_OK|MB_ICONSTOP "$1"
    SetErrorLevel 2
    Abort "$1"
  ${EndIf}
  Pop $1
  Pop $0
  ClearErrors
FunctionEnd
!macroend

!insertmacro ST_GuardControlFunction ST_CheckGuardUpdate check-update
!insertmacro ST_GuardControlFunction un.ST_CheckGuardUpdate check-update
!insertmacro ST_GuardControlFunction un.ST_RemoveGuard uninstall

; WinDivert stays loaded after its last client exits. An identical signed driver
; needs no write, service stop, elevation or reboot. Compare contents, not dates
; or version strings: a damaged/different file must never be silently retained.
Function ST_CompareDriver
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  Push $7
  Push $8
  Push $9
  Push $R0
  StrCpy $ST_DriverIdentical 0
  StrCpy $ST_DriverCompareTimedOut 0
  StrCpy $5 0
  StrCpy $6 0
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
  System::Alloc 65536
  Pop $5
  StrCmp $5 0 st_compare_close_both
  System::Alloc 65536
  Pop $6
  StrCmp $6 0 st_compare_close_both
  System::Call 'kernel32::GetTickCount() i.r9'
  st_compare_chunk:
    IntCmp $4 0 st_compare_equal
    System::Call 'kernel32::GetTickCount() i.R0'
    IntOp $R0 $R0 - $9
    ${If} $R0 >= ${ST_DRIVER_COMPARE_BUDGET_MS}
      StrCpy $ST_DriverCompareTimedOut 1
      Goto st_compare_close_both
    ${EndIf}
    ; A few block reads replace hundreds of thousands of per-byte syscalls.
    System::Call 'kernel32::ReadFile(p r0, p r5, i 65536, *i .r2, p 0) i.r8'
    IntCmp $8 0 st_compare_close_both
    IntCmp $2 0 st_compare_close_both
    System::Call 'kernel32::ReadFile(p r1, p r6, i r2, *i .r3, p 0) i.r8'
    IntCmp $8 0 st_compare_close_both
    StrCmp $2 $3 0 st_compare_close_both
    System::Call 'msvcrt::memcmp(p r5, p r6, p r2) i.r8 ?c'
    StrCmp $8 0 0 st_compare_close_both
    IntOp $4 $4 - $2
    Goto st_compare_chunk
  st_compare_equal:
    StrCpy $ST_DriverIdentical 1
  st_compare_close_both:
    ${If} $6 <> 0
      System::Free $6
    ${EndIf}
    ${If} $5 <> 0
      System::Free $5
    ${EndIf}
    FileClose $1
  st_compare_close_source:
    FileClose $0
  st_compare_done:
    Pop $R0
    Pop $9
    Pop $8
    Pop $7
    Pop $6
    Pop $5
    Pop $4
    Pop $3
    Pop $2
    Pop $1
    Pop $0
FunctionEnd

Function ST_EnsureDriver
  Push $0
  Push $1
  st_driver_check:
    ${If} $LANGUAGE == 1049
      DetailPrint "Проверка сетевого драйвера WinDivert…"
    ${Else}
      DetailPrint "Checking the WinDivert network driver…"
    ${EndIf}
  Call ST_CompareDriver
  ${If} $ST_DriverCompareTimedOut == 1
  st_driver_compare_timeout:
    StrCpy $0 "Checking WinDivert64.sys took too long. No application files were replaced. Retry after disk activity settles."
    ${If} $LANGUAGE == 1049
      StrCpy $0 "Проверка WinDivert64.sys заняла слишком много времени. Файлы приложения не заменены. Повторите после снижения нагрузки на диск."
    ${EndIf}
    IfSilent st_driver_failed
    MessageBox MB_RETRYCANCEL|MB_ICONSTOP "$0" IDRETRY st_driver_check
    Goto st_driver_failed
  ${EndIf}
  ${If} $ST_DriverIdentical == 1
    ${If} $LANGUAGE == 1049
      DetailPrint "Сетевой драйвер уже актуален. Замена не требуется."
    ${Else}
      DetailPrint "WinDivert64.sys: identical driver retained (no write required)."
    ${EndIf}
    Goto st_driver_done
  ${EndIf}

  st_driver_copy:
    ${If} $LANGUAGE == 1049
      DetailPrint "Копирование и проверка сетевого драйвера WinDivert…"
    ${Else}
      DetailPrint "Copying and verifying the WinDivert network driver…"
    ${EndIf}
    ; Unlike File / SetOverwrite try, failure is never treated as success.
    System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\secret-tunnel-WinDivert64.sys", w "$INSTDIR\tools\proxybridge\WinDivert64.sys", i 0) i.r0 ?e'
    Pop $1
    ${If} $0 <> 0
      Call ST_CompareDriver
      ${If} $ST_DriverCompareTimedOut == 1
        Goto st_driver_compare_timeout
      ${EndIf}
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
  ; Tauri normally checks this AFTER the hook. Close the old app first so it
  ; cannot arm a new policy after the preflight; guard capture remains active.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  Call ST_CheckGuardUpdate
  InitPluginsDir
  File "/oname=$PLUGINSDIR\secret-tunnel-WinDivert64.sys" "${ST_DRIVER_SOURCE}"
  CreateDirectory "$INSTDIR\tools\proxybridge"
  Call ST_EnsureDriver
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Closing a guarded GUI deliberately leaves capture active. Only an explicit
  ; uninstall may release it; an update must require the user's prior Stop.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${If} $UpdateMode == 1
    Call un.ST_CheckGuardUpdate
  ${Else}
    Call un.ST_RemoveGuard
  ${EndIf}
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
