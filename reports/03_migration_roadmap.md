# 03 — Feasibility matrix, migration roadmap, and honest percentages

## 1. What can realistically move to Rust vs. must stay native/JVM

| Area | Examples | Feasibility | Decision / rationale |
| --- | --- | --- | --- |
| Pure native computations behind JNI | `Utilities` AES-IGE/CTR/CBC, PBKDF2, directory size/cleanup/timestamp, `readlink` | **High, demonstrated** | No Android framework dependency; deterministic C ABI/JNI boundary; KAT + host-JVM differential + Android archive cross-compile feasible. Done for 12 methods. |
| Pure image/audio math helpers | bitmap filters, blur/gradient helpers, `fast-edge`, `genann`, audio sample helpers | **Medium–High** | Portable algorithms and good testability, but bitmap/JNI buffer/layout semantics and performance need per-function verification. Move incrementally behind unchanged JNI signatures. |
| SQLite wrapper / database layer | `SqliteWrapper.cpp`, Android SQLite glue | **Low–Medium** | Core SQLite is native C and widely battle-tested; Java `SQLiteDatabase`/cursor lifetimes and callbacks dominate. Could use a Rust SQLite wrapper only with a large JNI rewrite, high risk; keep C SQLite/bridge. |
| TLS/crypto primitives used elsewhere | BoringSSL TLS, hashing, random, certificates | **Low for now** | BoringSSL is security-critical, assembly-optimized, and used throughout code. Only isolated pure helpers (`Utilities` AES/PBKDF2) were migrated with exact semantics and tests. Do not replace TLS stack without dedicated security review. |
| Protocol/serialization (`tgnet`, TL) | ConnectionsManager native glue, TL parsing, MTProto engine | **Medium (existing Rust bridge)** | Upstream already has Rust `mtproto-engine`/`mtproto-ffi` (`mt_*`); expanding it can replace Java network/protocol logic only with strict protocol compatibility tests and Java callback bridging. Keep server compatibility and auth/session behavior unchanged. |
| Media codecs / containers | FFmpeg, libvpx, dav1d, openh264, opus/ogg, WebM muxer | **Low** | Assembly/SIMD performance, codec correctness, hardware/format edge cases, and large existing C code make Rust rewrite high-risk; Rust may orchestrate around them, not replace hot paths. |
| VoIP / WebRTC | WebRTC, tgcalls, libsrtp, rnnoise, audio device JNI | **Low** | Real-time audio/video, Android audio/camera/network threads, assembly/optimized C++; keep native, possibly add Rust for isolated control logic only after benchmarks. |
| UI, Activities, Android lifecycle | all `org.telegram.ui.*`, services, notifications, permissions, widgets UI | **Not suitable / keep Java/Kotlin** | Tightly coupled to Android framework, Java object graph, resources, callbacks, R8/reflection. Replacing would break original UI and app behavior. Keep thin JNI/FFI boundary if Rust logic is needed. |
| Wallet/widgets/lottie/ASR/LID | `wallet-engine`, `twidget`, `tlottie`, `tinyasr`, `tinylid` | **Already Rust upstream** | Extend existing Rust crates where new functionality is needed; do not re-port them. Widget engine is already a separate Rust shared library/process. |
| JNI load/registration hooks | `JNI_OnLoad`, `registerNativeTgNetFunctions`, `videoOnJNILoad`, `ffmpegOnJNILoad`, `tgvoipOnJNILoad` | **Keep C/C++** | Tiny glue that initializes multiple native subsystems and JNI registrations; no benefit moving now. |

## 2. Staged roadmap and exit criteria

### Stage 1 — Analyze sources (complete for scope of this report)
- Clone/preserve Telegram and TDLib history, record commits/submodule pins.
- Inventory source sizes, native methods, build graph, existing Rust, licensing.
- Evidence: reports 01/02, `data_submodules.json`, `submodule_clone.log`.

### Stage 2 — Architecture/dependency report (complete)
- Identify JNI/native boundaries, existing `libtgrust.a`/twidget architecture,
  prebuilt/NDK/Rust/Gradle constraints, feasibility matrix.
- Evidence: reports 02/03.

### Stage 3 — Reproducible baseline build (partially diagnosed; blocked on this host)
- Need an x86_64 Android build host (or complete pinned-toolchain setup) with
  NDK 27.2.12479018, SDK 36, CMake 3.22.1/Ninja/Make, full submodule checkouts,
  Gradle 9.9.2 and Maven deps, memory-safe Gradle JVM args, and required
  `BuildVars`/google-services config.
- Exit criterion: clean unmodified upstream debug APK builds reproducibly and
  installs/runs. **Not yet achieved here** (see report 04 for exact blockers).
- Current valuable partial result: all new Rust archives cross-compile with an
  arm64 NDK alternative, pass symbol checks, and link into a smoke `.so`.

### Stage 4 — Rust engine + Android integration (done for utilities component)
- Crate `utilities-rs` with AES/PBKDF2/dirs/JNI bridge; prebuild script creates
  symbol-localized `libtrutilities.a` per ABI; CMake imports and whole-archives
  it; `exports.map` exports JNI symbols.
- Provenance file `prebuild/include/UTILITIES_RUST_COMMITS`.

### Stage 5 — Component migration (iterative)
Pattern per component:
1. Inventory every caller, Java signature, thread/ABI assumption and legacy quirk.
2. Port to safe Rust crate (or extend existing Rust crate) with no API change.
3. Add known-answer/edge-case tests inside crate.
4. Add host differential test against original C implementation (or a reference
   oracle) and run it before deleting C code.
5. Cross-compile all four Android ABIs, verify only intended symbols are global,
   link-smoke with `exports.map`, record provenance/hashes.
6. Remove old C path only after tests pass; document behavior differences.
7. Re-run app feature tests, security tests, and benchmarks on device before
   expanding further.
8. Never count a component as migrated until build + tests pass.

### Stage 6 — Integration
- Link into real `libtmessages.49.so`, rebuild APK in a working baseline
  environment, install and exercise actual flows using the migrated methods:
  secret/chat media AES-IGE/CTR/CBC paths, cache directory scans/cleanup,
  passcode/account PBKDF2, file link/fd resolution, and all callers in
  `Utilities.java`.
- Ensure no duplicate JNI symbols (`jni.c`/`utilities.cpp` removed), no ABI
  mismatch, no regression in BoringSSL/other native code.

### Stage 7 — Verify features
- Full app smoke: launch/auth (with existing account/session compatibility),
  send/receive messages/media/files, secret chats/media, calls, cache cleanup,
  widgets/wallet, settings/passcode.
- Confirm no fake UI/messages/auth and no protocol changes.

### Stage 8 — Optimize
- Only after correctness: benchmark on representative arm64/armv7/x86_64/x86
  devices (AES-IGE/CTR/CBC throughput, PBKDF2, directory scan, readlink, JNI
  overhead). Tune `aes` hardware paths, codegen/LTO/strip, avoid regressions;
  never trade cryptographic correctness/security for speed.
- Current state: no device benchmarks or verified performance speedups;
  theoretical notes only (report 05).

### Stage 9 — Regression and security tests
- Expand KATs/differential tests, fuzzing of JNI argument validation and parser/
  directory paths, integer-overflow checks, thread-safety, side-channel review,
  APK instrumentation tests, feature regression suite, license/provenance check.

### Stage 10 — APK
- Produce debug/release APKs from official source with documented changes,
  reproducible build metadata, and test results. **Not yet produced**; blocked by
  Stage 3 environment/baseline issues. Do not distribute a release APK signed
  with dummy keystore or missing user's API/Firebase config.

## 3. Honest migration percentage

There is no single meaningful percentage; report multiple denominators and do
not count WIP, upstream Rust, or untested code as migrated.

**This migration's verified scope (host tests + Android archives built; APK/device
integration still pending):**

| Metric | Value | Notes |
| --- | ---: | --- |
| JNI functions migrated | **12** | All `Utilities` AES/PBKDF2/dir/readlink methods; old C removed |
| Share of Java `native` declarations | **12 / 436 ≈ 2.75%** | Upper bound; includes framework/native methods across modules |
| Original C/C++ lines replaced | **276 target lines** (244 in `jni.c` + 32 in `utilities.cpp`); diff removes 289 lines including headers | Original files total 324 lines; migrated functions were 85% of those two files |
| Share of main-repo C/C++ code lines | **276 / 87,339 ≈ 0.32%** (excluding headers); **276 / 183,074 ≈ 0.15%** including headers | From inventory table |
| Share of main app Java+Kotlin+C/C++ code lines | **276 / 1,821,315 ≈ 0.015%** | Java/Kotlin migration = **0%** |
| New Rust source lines | **1,710 total** (1,185 production + 525 unit tests) | Excludes README/harness C/Java |
| Upstream Rust (pre-existing, not our migration) | **825,087 lines** checked out (1,585 `.rs` files) | Includes vendored/third-party crates; official engines |
| Rust share of main-repo Java/Kotlin/C/C++/Rust lines | Pre-existing 3,964 ≈ **0.22%**; with new crate 5,674 ≈ **0.31%** | Main repo only, excludes submodule Rust |
| Rust share including Rust submodules + new crate | (825,087 + 3,964 + 1,710) = **830,761** lines; ≈**31.3%** of app Java/Kotlin + main C/C++ + all Rust lines (≈2.65M) | Misleading as "migration": the ~825k lines are official pre-existing/vendored Rust engines, not migrated Telegram UI/logic. Java/Kotlin remains ~94% of Java/Kotlin+Rust code lines. |

For clarity: **new migrated Rust is 1,710 lines vs ~1.73M Java/Kotlin (≈0.10% of
JVM source)**, and **12 of 436 native declarations** are migrated. The large
upstream Rust corpus is an existing asset, not progress made by this migration.

## 4. Recommended next candidate order (after baseline APK works)

1. Finish real APK/on-device verification of `utilities-rs` (Stage 6).
2. Migrate remaining pure, self-contained JNI helpers with no Java object graph:
   start with small functions in `image.cpp`/`utilities` surface (e.g., simple
   bitmap pixel computations, `fast-edge`/`genann` only if benchmarks show
   parity) using host differential tests.
3. Add Rust tests around JNI exception/validation behavior; fuzz malformed args.
4. Extend `mtproto-engine` integration only where protocol tests can prove
   byte-for-byte compatibility and no session/auth changes.
5. Leave Android UI/Kotlin/Java framework, WebRTC/tgcalls, codecs, BoringSSL
   TLS, and SQLite core native; optimize Rust boundary and call overhead instead.

Any later migration must repeat the same verification gates and update these
percentages only after build+tests pass.
