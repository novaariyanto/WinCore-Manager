# Security

## Principles

1. **Least privilege.** The UI runs as the signed-in user. Administrator rights are requested per batch via
   UAC only for operations Windows denies to the user.
2. **No generic executor.** The frontend can only call named, typed commands. There is no command that runs
   arbitrary programs, shell commands or PowerShell. The Tauri capability grants `core:default`, window
   show/hide/focus and the save/open dialogs only — no `shell`, `fs` or `http` plugin is included.
3. **Validated elevated IPC.** The elevated helper accepts `wincore-helper/1` requests containing only
   these operations: service start/stop/pause/resume/set-start-type, startup set-enabled/restore, task
   set-enabled/run, process terminate/set-priority, create restore point. Each operation is validated
   (names, paths, enum values) and Core Protection is re-evaluated in the helper.
4. **Core Protection cannot be bypassed.** There is no setting, flag or command to disable it.
5. **Nothing destructive by default.** Automation is off; rules start disabled; startup entries are
   disabled through the `StartupApproved` mechanism (like Task Manager), never deleted; services are never
   deleted; every change is backed up first.

## What WinCore never does

* Disable or tamper with antivirus, Windows Defender, firewall, UAC, Windows Update or SmartScreen.
* Load kernel drivers, inject code, bypass Protected Process Light, bypass UAC or use undocumented APIs to
  defeat Windows protections.
* Kill processes in a loop, "clean RAM" by emptying working sets, or clean the registry.
* Send telemetry or make network requests. The app has no network code path; CSP `connect-src` allows
  only the Tauri IPC endpoint.
* Download or execute files. (The installer's WebView2 bootstrapper download is performed by the official
  Tauri NSIS template from Microsoft, only when WebView2 is missing.)

## Storage Optimizer

* Every file action passes one validation gate (`storage/safety.rs`): strict path syntax (no `..`, device
  namespaces, streams or UNC), handle opened without following reparse points, final path must stay inside the
  scanned scope, identity (size + timestamps) must match the scan, deletion by the same handle.
* Protected: drive roots, Windows directories (System32, WinSxS, Installer, config), boot files, pagefile,
  hiberfil, swapfile, System Volume Information, Recovery, root-level `$` folders, WinCore data, user-protected
  folders and exclusions. Application data, program folders, databases and backups require an extra
  acknowledgement and are never cleaned automatically.
* Ownership and ACLs are never changed. Browser credentials, cookies, sessions, history and bookmarks are never
  part of a cleaning rule. Applications are never closed.
* Elevated storage operations are typed helper requests (delete validated files under fixed admin cleanup roots,
  DISM component cleanup, Delivery Optimization cache, fixed `defrag`/`chkdsk` arguments). Large helper requests
  are passed through a request file in WinCore's private helper folder, validated by name and deleted after use.
* Duplicate deletion keeps at least one copy and re-hashes both the copy to delete and the copy that remains.
* The security test report is in [STORAGE_OPTIMIZER_TEST_REPORT.md](STORAGE_OPTIMIZER_TEST_REPORT.md).

## Content Security Policy

`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: asset:;
connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; frame-ancestors 'none';
form-action 'none'`. The CSP allows only the app's own bundled scripts, so no third-party code can run in
the window. Tauri's `freezePrototype` option is **off**: it freezes `Object.prototype`, which breaks the
charting library (decimal.js-light assigns `valueOf` on its own prototype object).

## File exports and imports

Export paths come from the native save dialog and are validated again in the backend: absolute path,
allowed extension per command, not inside `%SystemRoot%` or Program Files, size limits. CSV output escapes
formula-leading characters (`= + - @`) to prevent spreadsheet formula injection. Imported backups,
settings and knowledge bases are schema-validated; imported automation rules are always disabled;
a knowledge base may not declare anything "protected" (protection is code-defined), and an optional
SHA-256 can be pinned.

## Logs

Activity logs record action, target, PID, actor, module, previous/new value, result, error code/message
and risk. They never store passwords, tokens or file contents.

## Code signing

Release artifacts are not signed unless an official code-signing certificate is supplied to
`scripts/sign.ps1` (or the `WINCORE_CERT_THUMBPRINT` secret in CI). WinCore never ships a self-signed
certificate and never claims to be signed when it is not. `scripts/checksums.ps1` prints the real
Authenticode status of every artifact.

## Auto-update

Disabled. "Check for updates" reports that no endpoint and signing key are configured. Enabling updates
requires configuring the Tauri updater with an HTTPS endpoint and a minisign public key; unsigned update
packages must never be accepted.

## Reporting vulnerabilities

Please report security issues privately to PT Altech Sistem Indonesia rather than in public issues.
