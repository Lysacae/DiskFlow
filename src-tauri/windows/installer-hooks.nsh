; Ferme DiskFlow avant l'installation pour remplacer les fichiers.
!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM diskflow.exe /T'
  Sleep 800
!macroend

!macro NSIS_HOOK_PREUPDATE
  nsExec::ExecToLog 'taskkill /F /IM diskflow.exe /T'
  Sleep 800
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM diskflow.exe /T'
  Sleep 800
!macroend
