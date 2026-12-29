# Storage Optimizer — Test & Benchmark Report

Date: 2026-12-29 · Machine: Windows 10 Home 22H2 (19045) x64, NVMe SSD (KBG40ZNT512G TOSHIBA), drives C: and D:.

## Automated tests

| Suite | Result |
| --- | --- |
| `cargo test --lib` (whole backend) | **119 passed, 0 failed** (70 existing + 49 storage; 1 ignored = benchmark) |
| `npx vitest run` | 15 passed |
| `npx tsc -b --noEmit` | clean |
| `npx eslint src/pages/storage src/locales src/services src/types` | clean |

Destructive tests run only inside folders created by the test (`target\e2e-scratch\…` or `%TEMP%`); no test
deletes, moves or modifies user files.

## Security tests

| Threat | Test | Result |
| --- | --- | --- |
| Path traversal / device paths / streams | `safety::syntax_rejects_traversal_devices_and_streams`, `e2e::scan_roots_are_validated` (`..`, `\\?\GLOBALROOT`, UNC, relative, missing) | refused |
| Junction / symlink redirection | `safety::junction_redirection_is_refused`, `e2e::file_replaced_by_junction_target_is_not_followed` (folder swapped for a junction after the scan; same-name same-size file behind it) | refused, target file intact |
| Loops through junctions while scanning | `walker::junction_loops_are_not_followed` | not followed |
| Root / system directory deletion | `safety::protected_locations`, `e2e::protected_system_files_are_never_actionable` (System32, WinSxS, Installer, registry hives, pagefile, hiberfil, System Volume Information, Recovery, drive root, Windows dir), `elevated_delete_refuses_non_allowlisted_roots` | Protected |
| Deletion outside the scan scope | `safety::scope_and_identity_are_enforced` | refused |
| Scan/delete race (file edited after scan) | `e2e::file_changed_after_scan_is_skipped` | skipped, edited file intact |
| Permanent delete without confirmation | `e2e::permanent_delete_requires_explicit_confirmation` | CONFIRMATION_REQUIRED |
| Duplicates: deleting every copy | `e2e::duplicates_always_keep_one_copy` | whole group refused |
| Duplicates: kept copy changed after scan | `e2e::duplicate_keeper_changed_blocks_deletion` | refused (**bug found and fixed**: keeper was checked by size/time only, now re-hashed) |
| Empty folder receives a file after the scan | `e2e::empty_folder_that_got_a_file_is_kept` | kept |
| Quarantine tampering | `quarantine::tampered_quarantine_is_refused_and_retention_deletes` | restore refused |
| Restore overwriting | `quarantine::quarantine_restore_roundtrip_with_conflict`, `fsx::rename_by_handle_never_overwrites` | never overwrites |
| Browser credentials / project deps in rules | `cleaner::rule_catalog_is_safe_by_default` | none present; Recycle Bin and non-Safe never pre-selected |
| Fake progress | `mod::job_progress_is_never_fake` | indeterminate when unknown, estimate capped < 100 % |
| Unsafe defaults | `mod::default_settings_are_safe_and_valid` | automatic cleaning and background scans off |

## Benchmark (real data, read-only)

`cargo test --release --lib storage::e2e_tests::bench_real_scans -- --ignored --nocapture`
Root: `C:\Users\Nova` (NVMe SSD), automatic thread count (6 for NVMe), low priority. Memory = working set of
the test process.

| Scan | Files | Folders | Data | Time | Files/s | Peak memory | Result |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Analyzer (cold cache) | 1,615,255 | 322,761 | 101.2 GB | 93.6 s | 17,261 | 96 MB | — |
| Analyzer (warm cache) | 1,615,260 | 322,761 | 101.2 GB | 28.2 s | 57,353 | 96 MB | — |
| Large files ≥ 100 MB | 1,615,260 | 322,765 | 101.2 GB | 30.5 s | 52,965 | 96 MB | 135 files |
| Duplicates ≥ 1 MB (SHA-256) | 1,615,299 | 322,765 | 101.2 GB | 83.2 s | 19,409 | 96 MB | 880 groups, 12.4 GB reclaimable |
| Empty folders | 1,615,339 | 322,766 | — | 73.0 s | 22,140 | 157 MB | 14,087 folders |
| Smart Cleaner scan | — | — | — | 3.5 s | — | — | 19 categories, 198,548 items, 129.9 MB Safe |

11–12 errors per scan are folders the standard user cannot read (access denied); they are reported, not hidden.
Numbers are from a single run on one machine and will vary with cache state, disk type and other load.
No performance target is claimed beyond these measurements.

## Not tested / limitations of this report

* The UI was type-checked and linted, not exercised by automated UI tests; manual click-through is still needed.
* Elevated paths (UAC helper for admin cleanup roots, DISM, Delivery Optimization, defrag/chkdsk via helper)
  were not executed in tests (they need an interactive UAC prompt). Their validation logic is unit-tested.
* `chkdsk /f` scheduling and drive optimization were not run on this machine.
* HDD, SATA SSD, USB, network drives and ARM64 were not tested (only NVMe hardware was available).
* Scheduled runs were tested for timing/validation logic, not over real days.
* Recycle Bin operations were not exercised in automated tests (they would touch the user's Recycle Bin).
