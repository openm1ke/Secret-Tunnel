Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!define MAINBINARYNAME "secret-tunnel-installer-test"
!define PRODUCTNAME "Secret Tunnel installer test"

; The fixture never terminates a process or loads a real kernel driver.
!macro CheckIfAppIsRunning executableName productName
!macroend
Var UpdateMode
!include "${ST_HOOK_SOURCE}"

Name "Secret Tunnel installer test"
OutFile "${ST_FIXTURE_OUTPUT}"
InstallDir "$TEMP\secret-tunnel-installer-test"
RequestExecutionLevel user
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"

Section Install
  !insertmacro NSIS_HOOK_PREINSTALL
  SetOutPath "$INSTDIR"
  File "/oname=app-marker.txt" "${ST_APP_SOURCE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

Function un.onInit
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
FunctionEnd

Section Uninstall
  !insertmacro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\app-marker.txt"
  Delete "$INSTDIR\uninstall.exe"
  !insertmacro NSIS_HOOK_POSTUNINSTALL
SectionEnd
