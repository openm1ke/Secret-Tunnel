Unicode true
!include "FileFunc.nsh"
Name "Secret Tunnel guard installer test control"
OutFile "${ST_CONTROL_OUTPUT}"
RequestExecutionLevel user
SilentInstall silent
Section
  ${GetParameters} $0
  ReadEnvStr $1 ST_FIXTURE_GUARD_LOG
  StrCmp $1 "" +5
    FileOpen $2 "$1" a
    FileSeek $2 0 END
    FileWrite $2 "$0$\r$\n"
    FileClose $2
  ReadEnvStr $1 ST_FIXTURE_GUARD_RESULT
  StrCmp $1 "" 0 +2
    StrCpy $1 0
  SetErrorLevel $1
SectionEnd
