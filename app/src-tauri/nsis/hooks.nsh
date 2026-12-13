!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'sc.exe stop FreeDeskService'
  nsExec::ExecToLog 'taskkill /F /IM freedesk-daemon.exe'
  nsExec::ExecToLog 'taskkill /F /IM easytier-core.exe'
  nsExec::ExecToLog 'taskkill /F /IM Moonlight.exe'
  Sleep 800
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog '"$INSTDIR\freedesk-daemon.exe" --install-service'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog '"$INSTDIR\freedesk-daemon.exe" --uninstall-service'
  nsExec::ExecToLog 'taskkill /F /IM Moonlight.exe'
  Sleep 800
!macroend
