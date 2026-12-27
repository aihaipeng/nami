; Clean up Nami's per-user launch-at-login registry entries on full uninstall.
; Skip during NSIS over-install / in-app updates ($UpdateMode = 1) so launch-at-login is preserved.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Nami"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Nami"
  ${EndIf}
!macroend
