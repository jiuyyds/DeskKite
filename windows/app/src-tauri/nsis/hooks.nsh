!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM SteedDesk.exe'
  nsExec::ExecToLog 'taskkill /F /IM DeskKite.exe'
  nsExec::ExecToLog 'sc.exe stop FreeDeskService'
  nsExec::ExecToLog 'taskkill /F /IM freedesk-daemon.exe'
  nsExec::ExecToLog 'taskkill /F /IM easytier-core.exe'
  Sleep 800
!macroend

!macro NSIS_HOOK_POSTINSTALL
  FileOpen $0 "$INSTDIR\install-lang.txt" w
  FileWrite $0 "$LANGUAGE"
  FileClose $0
  nsExec::ExecToLog '"$INSTDIR\freedesk-daemon.exe" --install-service'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM SteedDesk.exe'
  nsExec::ExecToLog 'taskkill /F /IM DeskKite.exe'
  nsExec::ExecToLog '"$INSTDIR\freedesk-daemon.exe" --uninstall-service'
  Delete "$INSTDIR\install-lang.txt"
  Sleep 800
!macroend
