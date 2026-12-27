# Contributing

## Environment

| Tool | Version |
|---|---|
| Rust | ≥ 1.95 |
| Node.js | 22.22.2+ within 22, 24.15.0+ within 24, or 26+ (CI uses Node 22) |
| PowerShell | **7 (`pwsh`)** — `check-versions`, `check-commands`, `smoke:*`, `package-portable` are `.ps1` scripts and Windows PowerShell 5.1's `powershell.exe` is not a substitute |
| Windows | 10/11 (backend is Windows-only) |

## Commands

To run the full test job without building installers on a push to main, put
`[test-only]` on a separate line in the body of the last commit in that push.
Manual CI runs and ordinary main pushes still include packaging. A skipped
package job cannot satisfy the release gate. Use an unmarked main push for
the release candidate.

```powershell
# Frontend
npm ci
npm run build      # tsc + vite
npm run coverage   # vitest + coverage gate
npm run lint
npm run test:scripts # CLI regression tests
npm run check:i18n   # read-only unused-key gate; never prunes files
npm run check-versions
npm run check-commands
npm run check:reviews-index   # local-only: docs/ is gitignored, CI skips it
pwsh -NoProfile -File scripts/check-workflows-enabled.ps1
pwsh -NoProfile -File scripts/test-release-signing-policy.ps1
pwsh -NoProfile -File scripts/test-updater-signature.ps1

# Backend
cd src-tauri
cargo test --workspace
# Refusal path for a missing reboot-delete target: pure temp-dir fixture, no
# system state touched — runs as part of the default suite.
cargo test schedule_missing_path_no_panic
cargo fmt --check
cargo clippy --all-targets -- -D warnings
# Microbenchmarks for hot pure guards (dev-only; CI compiles them via
# clippy --all-targets but never runs them).
cargo bench
# CycloneDX and license notices (both lockfiles are resolved by the script).
cd ..
node scripts/make-sbom.mjs --check-notices
node scripts/make-sbom.mjs
# Regenerate and review the notices when changing release dependencies.
node scripts/make-sbom.mjs --notices THIRD-PARTY-NOTICES.md
cd src-tauri

# Run the Windows x64 CI audits. The Rust check requires the locked sources.
# It verifies the exact Linux-only tauri-plugin-single-instance 2.4.4 to
# zbus 5.19.0 dependency and its absence from the Windows release graph
# before excluding RUSTSEC-2026-0724 for this invocation. When either package
# changes, recheck the upstream fix and remove the exception when possible.
# Plain cargo audit still reports the full cross-platform lockfile.
cargo fetch --locked
node ../scripts/audit-rust.mjs
npm --prefix .. audit --omit=dev --audit-level=high
# Targeted race fixture: requires Developer Mode or symlink privilege.
# CI and release run it explicitly; do not run every ignored system test.
cargo test copy_dir_refuses_file_swapped_to_symlink_after_enumeration -- --ignored
# Elevated only: isolated ProgramData key store, restricted same-user token ACLs,
# privileged backup/restore, restricted-token restore rejection, marker recovery
# and fail-closed key loss. No production key touched.
cargo test privileged_key_store_acl_and_missing_state_regression -- --ignored

# Ignored tests: what actually runs, and what is manual.
#
# CI runs the native checks and fixtures listed below. For other local
# tests, use `cargo test -- --list --ignored` and check the ignore reason before running them.
#
# | 测试 | 执行方式 | 它会动什么 |
# | --- | --- | --- |
# | `copy_dir_refuses_file_swapped_to_symlink_after_enumeration` | CI 自动 | 纯 temp dir；需要 symlink 特权或开发者模式 |
# | `privileged_key_store_acl_and_missing_state_regression` | CI 自动 | 测试 seals-root 下的隔离 ProgramData ACL 夹具；需要提权 token |
# | `startup_folder_approved_fixture_matches_complete_filenames` | 默认套件 | 在独立的 HKCU 临时子项中写入测试数据，结束时清理 |
# | `encrypted_migration_sources_and_destinations_keep_plaintext_unpublished` | Windows CI 专项 | 在支持 EFS 的 NTFS 临时目录中加密测试文件，需要可加密的测试账户 |
# | `rename_value_refuses_existing_destination_without_changing_either` | 手动 | 往真实 HKCU Run 写/删带唯一前缀的临时值（RAII 清理）；需 `REMOVA_TEST_ALLOW_SYS_MUTATION=1` |
# | `read_reg_path_value_reads_real_user_environment` | CI 自动 | 只读，原生读 `HKCU\Environment` 的 Path |
# | `service_image_string_reads_real_image_paths` | CI 自动 | 只读，枚举 `HKLM64\SYSTEM\CurrentControlSet\Services` |
# | `restore_point_nonfatal` | 手动 | **创建真实系统还原点**（名称 `Remova test`）；需 `REMOVA_TEST_ALLOW_SYS_MUTATION=1` |
#
#   real registry / real machine state (stock machines may lack the fixture):
cargo test read_reg_path_value_reads_real_user_environment -- --ignored
cargo test service_image_string_reads_real_image_paths -- --ignored
cargo test manage::tests::startup_folder_approved_fixture_matches_complete_filenames -- --exact
# Disposable EFS-capable NTFS environment:
cargo test --locked migrate::tests::encrypted_migration_sources_and_destinations_keep_plaintext_unpublished -- --ignored --exact
# Full app (repository root)
cd ..
npx tauri dev
npx tauri build
npm run smoke:dist      # after a build (npm run build or tauri build)
npm run smoke:app
npm run smoke:launch
npm run smoke:portable  # after package:portable
```

## Optional system-writing tests

Run this block only on a disposable Windows test machine. The first test may
create a real system restore point named `Remova test`; the second writes and
removes temporary values in the real `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
key and may trigger security software. Run from the repository root:

```powershell
Push-Location src-tauri
$previousMutationOptIn = $env:REMOVA_TEST_ALLOW_SYS_MUTATION
try {
  $env:REMOVA_TEST_ALLOW_SYS_MUTATION = "1"
  cargo test sysops::tests::restore_point_nonfatal -- --ignored --exact
  cargo test rename_value_refuses_existing_destination_without_changing_either -- --ignored
} finally {
  if ($null -eq $previousMutationOptIn) {
    Remove-Item Env:REMOVA_TEST_ALLOW_SYS_MUTATION
  } else {
    $env:REMOVA_TEST_ALLOW_SYS_MUTATION = $previousMutationOptIn
  }
  Pop-Location
}
```

## Conventions

- Conventional Commits (`feat:`, `fix:`, `refactor:`, `test:`, `docs:`).
- Keep zh/en i18n keys in lockstep (`src/i18n/index.ts` has a compile-time key-parity check).
- `node scripts/find-dead-i18n.mjs` reports unused keys; `--check` fails on them without
  writing files. Use `--prune` explicitly when removing keys, then review the diff.
  This is a conservative text-reference check, not a semantic TypeScript analysis.
- New Tauri commands that do IO must be `async` + `spawn_blocking`.
- Safety gates live in `src-tauri/src/safety.rs` — do not duplicate `is_safe_fs`. Anything about to
  *delete* must use `is_safe_fs_for_delete` (delete-grade gate) via `policy::gate_cleanup_item`.
- Prefer absolute `System32` paths for system tools (`regops::sys_tool`).

## Pull requests

1. Run `cargo test --workspace` and `npm run coverage` before opening.
2. Keep diffs focused; no drive-by reformatting.
3. Update `CHANGELOG.md` for user-visible changes.

## Backup seal compatibility

RSEAL2 backup/restore requires elevation. Its CNG HMAC key lives in the OS Known
Folder ProgramData/RemovaSealKeys, protected for SYSTEM and Administrators only.
A missing key in an existing store is an error, never automatic regeneration.
RSEAL1 sessions remain available for inspection/manual export; automatic restore
rejects them. Backup is one-shot per session and signs private staging snapshots,
including path.json and only the selected registry import target. New sessions
also bind the file and directory manifest to the seal. The verifier retains
support for older RSEAL2 sessions. Those created without file digests provide
integrity for the path map and system snapshots only. The seal does not protect
against replay of an earlier valid state of the same session.
Tests with a seals-root override use a compile-time test key; production has no
key override, environment key, or generic signing IPC. The Commands section
lists which ignored tests CI and Release run by name and which require manual
execution. Report separately any test that was skipped.

## Build reproducibility (measured)

Two `cargo clean && cargo build --release` runs on the same machine, source tree and toolchain produce **byte-different** `remova.exe` binaries (measured 2026-10-25: three clean builds, three distinct SHA256 digests; the MSVC-linked image embeds nondeterministic data, typically the PDB GUID and linker records). Consequences:

- `SHA256SUMS.txt` on a Release page verifies **download integrity against that release's artifacts**; it does not claim cross-build reproducibility.
- If reproducible releases are ever needed, deterministic linking on MSVC or a toolchain switch must be evaluated and measured first — do not document reproducible builds until then.
