; WinCore Manager - NSIS installer hooks (included by the Tauri NSIS template).
;
; Uninstall behaviour:
;  * Before files are removed, the uninstaller asks WinCore how many Windows changes it made
;    that were never restored (services, startup items, scheduled tasks, power plan). If there
;    are any, the user is offered to restore them first. Restoration runs through WinCore's own
;    backup engine with conflict detection; nothing is restored silently.
;  * The "Run at sign-in" entry WinCore created in HKCU\...\Run is removed.
;  * WinCore's data folder (%LOCALAPPDATA%\WinCoreManager: database, logs, backups) is only
;    deleted when the user ticks "Delete the application data" on the uninstaller page.
;  * During updates ($UpdateMode = 1) none of this runs.

!macro NSIS_HOOK_PREINSTALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ${If} ${FileExists} "$INSTDIR\WinCoreManager.exe"
      ExecWait '"$INSTDIR\WinCoreManager.exe" --pending-changes' $0
      ${If} $0 > 0
        ${If} ${Cmd} `MessageBox MB_YESNO|MB_ICONQUESTION "WinCore Manager made $0 change(s) to Windows (services, startup items, scheduled tasks or power plan) that have not been restored.$\r$\n$\r$\nRestore these changes before uninstalling? Items that were changed again by something else are left untouched.$\r$\n$\r$\nWinCore Manager membuat $0 perubahan pada Windows yang belum dipulihkan. Pulihkan sebelum menghapus aplikasi?" /SD IDNO IDYES`
          ExecWait '"$INSTDIR\WinCoreManager.exe" --restore-pending' $1
          DetailPrint "WinCore restore finished (failed items: $1)"
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "WinCore Manager"
    ${If} $DeleteAppDataCheckboxState = 1
      RMDir /r "$LOCALAPPDATA\WinCoreManager"
    ${EndIf}
  ${EndIf}
!macroend
