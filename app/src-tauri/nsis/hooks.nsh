!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'sc.exe stop FreeDeskService'
  nsExec::ExecToLog 'taskkill /F /IM freedesk-daemon.exe'
  nsExec::ExecToLog 'taskkill /F /IM easytier-core.exe'
  nsExec::ExecToLog 'taskkill /F /IM Moonlight.exe'
  Sleep 800
!macroend

!macro NSIS_HOOK_POSTINSTALL
  FileOpen $0 "$INSTDIR\install-lang.txt" w
  FileWrite $0 "$LANGUAGE"
  FileClose $0
  nsExec::ExecToLog '"$INSTDIR\freedesk-daemon.exe" --install-service'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog '"$INSTDIR\freedesk-daemon.exe" --uninstall-service'
  nsExec::ExecToLog 'taskkill /F /IM Moonlight.exe'
  Delete "$INSTDIR\install-lang.txt"
  Sleep 800
!macroend
