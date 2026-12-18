; NSIS hooks for the Windows installer (bundle > windows > nsis > installerHooks, set only in
; tauri.bundle-windows.conf.json). Tauri's own check closes the window app (mypal-app.exe), but the
; background agent and the ChironDB it started keep mypal-agent.exe and chirondb.exe open: an
; upgrade could not replace them and an uninstall could not delete them. Stop them first.
;
; - Only processes running from this install dir are stopped; a dev build elsewhere is left alone.
;   The dir goes to PowerShell through an environment variable, so quotes in it cannot break out.
; - Force-stop, because asking the agent (POST /api/shutdown) needs the per-user API token, and
;   the agent itself force-stops ChironDB on Windows too (there is no SIGTERM there).
; - The agent goes first: otherwise it could restart the ChironDB it owns.
!macro MYPAL_STOP_PROCESSES
  System::Call 'Kernel32::SetEnvironmentVariable(t "MYPAL_INSTDIR", t "$INSTDIR\")'
  ; CIM, not Get-Process: the installer is 32-bit, and a 32-bit PowerShell cannot read a 64-bit
  ; process's path through Get-Process.
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "foreach ($$n in 'mypal-agent.exe', 'chirondb.exe') { Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq $$n -and $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$env:MYPAL_INSTDIR, 'OrdinalIgnoreCase') } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force; Wait-Process -Id $$_.ProcessId -Timeout 10 -ErrorAction SilentlyContinue } }"`
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro MYPAL_STOP_PROCESSES
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro MYPAL_STOP_PROCESSES
!macroend
