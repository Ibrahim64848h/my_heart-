# Reports index

This workspace contains a staged, source-compatible Rust migration of the official
Telegram Android repository. The reports distinguish what is **verified** from
what is planned or blocked; no unbuilt or unverified component is counted as
migrated.

| Report | Contents |
| --- | --- |
| [01_source_inventory.md](01_source_inventory.md) | Upstream provenance, commits, licenses, source-size inventory, existing Rust code, native surface. |
| [02_architecture_and_dependencies.md](02_architecture_and_dependencies.md) | App layers, JNI/native dependency graph, build/link architecture, compatibility constraints. |
| [03_migration_roadmap.md](03_migration_roadmap.md) | Feasibility matrix, what moves to Rust vs. stays native/JVM, staged roadmap, honest migration percentages. |
| [04_build_and_test_report.md](04_build_and_test_report.md) | Completed host/Android verification, artifacts, exact commands, APK baseline-build blockers. |
| [05_performance_and_security.md](05_performance_and_security.md) | Preliminary performance/correctness/security assessment, benchmark plan, follow-up gates. |

Machine-readable data: [data_submodules.json](data_submodules.json) and
[submodule_clone.log](submodule_clone.log).

## Current status (2026-12-23)

- Upstream Telegram Android `13.4.6 (7421)` at commit `4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7`; TDLib standalone clone at `efc8bd090f5e26358dab9019714202c79ce5723e`.
- **Migrated and test-verified on host:** all 12 `org.telegram.messenger.Utilities` JNI methods (AES-256 IGE/CTR/CBC, PBKDF2-HMAC-SHA512, directory helpers, `readlink`, `readlinkFd`), now implemented in `TMessagesProj/jni/utilities-rs` and removed from `jni.c`/`utilities.cpp`.
- **Android archives built:** `libtrutilities.a` for all four ABIs, each exporting only the 12 JNI symbols; the `arm64-v8a` archive linked into a shared-library smoke test with the app's `exports.map` and exported all 12 symbols.
- **Not yet verified:** full Gradle/CMake APK build (blocked on this aarch64 host; see report 04), on-device execution/feature tests, performance benchmarks, release signing/APK output.
