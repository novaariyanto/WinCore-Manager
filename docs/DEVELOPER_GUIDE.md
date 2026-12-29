# Developer guide

## Layout

```
src/                      React + TypeScript frontend
  components/ui/          UI kit (buttons, cards, dialogs, virtualized DataTable)
  components/             badges, charts, process icons
  layouts/AppLayout.tsx   sidebar + top bar
  pages/                  one file per page (lazy-loaded)
  services/api.ts         typed wrappers for every backend command
  stores/app.ts           zustand store (settings, navigation, admin state)
  locales/en.ts, id.ts    English / Bahasa Indonesia
  types/index.ts          TypeScript mirrors of the Rust structs
tests/                    vitest unit tests
src-tauri/
  src/commands/           Tauri commands (thin, run blocking work on the blocking pool)
  src/<module>/           domain modules (see ARCHITECTURE.md)
  migrations/             SQLite migrations
  resources/              knowledge_base.json (embedded at compile time)
installer/nsis-hooks.nsh  uninstall hooks (restore changes, remove data)
scripts/                  packaging, checksums, signing
```

## Adding a backend command

1. Implement the logic in the domain module and return `AppResult<T>`.
2. Add a `#[tauri::command] pub async fn` in `src-tauri/src/commands/<area>.rs`. Use `blocking(&state, |s| …)`.
3. Every command that changes the system must:
   * evaluate Core Protection (`protection::check_*` + `authorize`),
   * create a backup item before the change when `backupBeforeChanges` is on,
   * log through `logging::record` (success, failed and blocked),
   * route administrator-only work through `security::run_privileged` with a typed `PrivilegedOp`.
4. Register it in `generate_handler!` in `src-tauri/src/lib.rs`.
5. Add a wrapper in `src/services/api.ts` and the types in `src/types/index.ts`.
6. Add strings to **both** `en.ts` and `id.ts` (tsc fails otherwise).

## Adding a privileged operation

Add a variant to `ipc::PrivilegedOp`, validate it in `security::validate_op`, execute it in
`security::execute` (re-check protection there) and implement `target()`. Never add an operation that
takes a free-form command line or path to execute.

## Tests

```powershell
npm test                       # frontend
cd src-tauri; cargo test --lib # backend
```

Backend tests use only safe targets: a dummy `cmd.exe /c ping` child process started by the test,
temporary HKCU values with unique names (deleted afterwards), in-memory SQLite databases, and read-only
queries of services, tasks, metrics and system information. No test terminates or reconfigures a real
Windows component. Tests that need administrator rights assert the correct `ACCESS_DENIED` /
`PROTECTED` behaviour when run as a standard user.

## Style

* Rust: `cargo fmt` (max width 160), `cargo clippy -- -D warnings`.
* TypeScript: strict mode, ESLint (typescript-eslint + react-hooks).
* No placeholder features: if something is unavailable on a machine, return a clear N/A explanation
  instead of a fabricated value.
