# 04 — Build and test verification report

## 1. Verification status summary

| Gate | Status | Evidence |
| --- | --- | --- |
| Rust unit tests (host) | **PASS** | `cargo test --offline`: 18/18 passed, 0 failed |
| Host JNI differential test vs. original C wrappers | **PASS** | 78-line common transcript identical; 3 additional BoringSSL-specific PBKDF2 assertions passed |
| Java API unchanged | **PASS (by inspection)** | `Utilities.java` untouched; 12 native signatures preserved |
| C files still compile as translation units | **PASS** | `cc -fsyntax-only` on `jni.c`; `c++ -fsyntax-only` on `utilities.cpp` |
| Android Rust archive build, all 4 ABIs | **PASS** | `libtrutilities.a` built for arm64-v8a, armeabi-v7a, x86_64, x86; 12 global exported symbols each |
| Symbol hiding/prelink check | **PASS** | each archive has exactly 12 defined external globals (the JNI methods), 0 `.debug` sections |
| Android shared-library link smoke test (`exports.map`) | **PASS (arm64-v8a only)** | linked with dummy `JNI_OnLoad`/`JNI_OnUnload`; dynsym shows all 12 `Java_org_telegram_messenger_Utilities_*`; NEEDED `libdl.so`, `libc.so` |
| Full CMake/Gradle Android APK build | **NOT RUN / BLOCKED** | see §5 blockers; no APK produced |
| On-device/Android runtime tests | **NOT RUN** | requires installable APK/device environment |
| Performance benchmarks (device) | **NOT RUN** | see report 05 |
| Release APK / signing | **NOT PRODUCED** | blocked by baseline build and release config requirements |

## 2. Environment used

- Host: Ubuntu 24.04 aarch64 chroot, 8 cores, 7.3 GiB RAM, ~43 GB free disk.
- JDK: OpenJDK 21.0.13.1 (local, `toolchain/jdk21`).
- Android SDK: platform 36 + build-tools 36.0.0 (`toolchain/android-sdk`), 472 MB; **no CMake/Ninja** installed there.
- Android NDK: `r31-beta1` (`31.0.16996043-beta1`, `toolchain/android-ndk-r31-beta1`, 2.1 GB) with `linux-arm64` prebuilts. This is **not** the repo-pinned NDK 27.2.12479018, which ships x86_64 host prebuilts only. NDK r31 beta has compiler wrappers from API 23 upward; API 23 matches app `minSdk 23`.
- Rust: rustup stable `1.100.1` (`20ddd0171 2026-11-25`) with host `aarch64-unknown-linux-gnu` and Android targets `aarch64-linux-android`, `armv7-linux-androideabi`, `i686-linux-android`, `x86_64-linux-android`.
  - Upstream `rust-bundle/rust-toolchain.toml` pins `1.99.1`; leaf crates pin `1.96.1`; neither pinned toolchain was available offline. New crate was built with stable 1.100.1 (`RUSTUP_TOOLCHAIN=stable`).
- Host C toolchain: extracted local GCC/binutils under `toolchain/host`, wrappers `toolchain/bin/cc` and `c++`; `toolchain/env.sh` sets JDK/SDK/Rust paths and `LD_LIBRARY_PATH` for host libs.
- Host `cmake`, `ninja`, `make`, `gradle` are **not installed** on PATH.

## 3. Completed tests and commands

### 3.1 Rust unit tests

```bash
source /home/ubuntu/telegram-rust/toolchain/env.sh
cd /home/ubuntu/telegram-rust/upstream/Telegram/TMessagesProj/jni/utilities-rs
RUSTUP_TOOLCHAIN=stable cargo test --offline
```

Result: **18 passed; 0 failed** (`crypto` KAT/roundtrip/edge cases, CTR
128-bit carry plus file-offset behavior, CBC/IGE partial blocks, PBKDF2
BoringSSL quirks, directory filters/symlinks/timestamps/clearDir).

### 3.2 Host-JVM differential test (Rust vs original C reference)

```bash
bash /home/ubuntu/telegram-rust/upstream/Telegram/TMessagesProj/jni/utilities-rs/tests/jni/run_jni_tests.sh
```

What it does:

- Builds `target/debug/libtrutilities.so` (Rust cdylib).
- Compiles `tests/jni/ref/ref_utilities.c`, a reference copy of the original
  JNI wrappers from `jni.c`/`utilities.cpp`, against the host's OpenSSL 3
  `libcrypto` as a test oracle.
- Compiles `Utilities.java` (test mirror of the native signatures) and
  `HostTest.java`, runs identical deterministic calls against both libraries
  with stdin redirected from `/dev/null` (so `readlinkFd(0)` resolves
  `/dev/null`), and diffs transcripts.

Result: **PASS** — 78 common transcript lines match byte-for-byte, covering all
12 methods, in-place mutations, IV write-back behavior, offsets/lengths, directory
filters/timestamps/clear, invalid inputs, readlink/readlinkFd. Rust additionally
verifies BoringSSL-pinned PBKDF2 behavior (`iterations==0` returns 0 and produces
the same output as one iteration; `iterations==1` returns 1). Host OpenSSL 3
differs on that `iterations=0` quirk, so those three lines are checked separately
and excluded from the common diff.

Known scope limits of the host oracle: host OpenSSL 3 (not BoringSSL) is used
for AES/IGE/CBC/CTR; aligned complete-block calls are tested, and the Rust unit
tests check trailing-partial-block behavior and BoringSSL CTR carry semantics
directly against reference implementations. Android runtime execution is not yet
covered.

### 3.3 Android cross-compilation of `libtrutilities.a`

```bash
source /home/ubuntu/telegram-rust/toolchain/env.sh
export ANDROID_NDK_HOME=/home/ubuntu/telegram-rust/toolchain/android-ndk-r31-beta1
bash /home/ubuntu/telegram-rust/upstream/Telegram/TMessagesProj/jni/prebuild/build_utilities_rust.sh
```

Script behavior:

- Profile release, `--locked --offline`, LTO/codegen settings from crate profile;
  `--remap-path-prefix` for deterministic paths, `-Cdebuginfo=0`.
- On arm64-v8a, passes `--cfg aes_armv8` so `aes 0.8.4` can use ARMv8 Crypto
  Extensions with runtime detection (and software fallback).
- Uses NDK clang as linker/CC per target, API 23.
- Prelinks with `ld.lld -r --whole-archive`, localizes all globals except
  `Java_org_telegram_messenger_Utilities_*` via
  `llvm-objcopy --wildcard --keep-global-symbol=...`, archives with `llvm-ar rcD`.
- Applies `finalize_archive`: strip debug + remove `.comment`, mode 0644.
- Writes `prebuild/include/UTILITIES_RUST_COMMITS`.

Artifacts and SHA-256 (this build):

| ABI | Archive | Bytes | SHA-256 | Global external symbols | `.debug` sections |
| --- | --- | ---: | --- | ---: | ---: |
| arm64-v8a | `prebuild/lib/arm64-v8a/libtrutilities.a` | 13,700,122 | `84fbb396b51c5d5b2c05eb3134171057dab7973b5c8437bff82e36b4e20060c9` | 12 | 0 |
| armeabi-v7a | `prebuild/lib/armeabi-v7a/libtrutilities.a` | 13,879,498 | `5a1ec8111a404329f25784dc0a2d233c9555943a010d943cde2a39073fb9b92b` | 12 | 0 |
| x86 | `prebuild/lib/x86/libtrutilities.a` | 13,136,310 | `7d04d8dd845352b0281ee748eaefefc75ef619d72195927e80c713d331533122` | 12 | 0 |
| x86_64 | `prebuild/lib/x86_64/libtrutilities.a` | 13,769,794 | `696f1a9e1c9d4db7c5e41cb682a831e890913ac2951d6bbcaef4e16c11f03b27` | 12 | 0 |

`prebuild/include/UTILITIES_RUST_COMMITS`:

```text
arm64-v8a rustc=1.100.1 telegram=4a0740dc2a41-dirty crate=utilities-rs
armeabi-v7a rustc=1.100.1 telegram=4a0740dc2a41-dirty crate=utilities-rs
x86 rustc=1.100.1 telegram=4a0740dc2a41-dirty crate=utilities-rs
x86_64 rustc=1.100.1 telegram=4a0740dc2a41-dirty crate=utilities-rs
```

Note: `"telegram=...-dirty"` reflects the uncommitted migration changes in the
source tree; the base commit is `4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7`.

### 3.4 Link smoke test with `exports.map`

A temporary minimal `.so` was linked from a dummy C file defining `JNI_OnLoad`/
`JNI_OnUnload` plus the arm64-v8a archive:

```bash
NDK=toolchain/android-ndk-r31-beta1
B=$NDK/toolchains/llvm/prebuilt/linux-arm64/bin
$B/aarch64-linux-android23-clang -shared -fPIC dummy.c \
  -I$JAVA_HOME/include -I$JAVA_HOME/include/linux \
  -Wl,--whole-archive prebuild/lib/arm64-v8a/libtrutilities.a -Wl,--no-whole-archive \
  -Wl,--version-script=exports.map -Wl,--gc-sections \
  -Wl,-z,max-page-size=16384 -o /tmp/trlink/libdummy.so
```

Result: link succeeded; `llvm-nm -D --defined-only` lists all 12
`Java_org_telegram_messenger_Utilities_*` symbols; `NEEDED` = `libdl.so`,
`libc.so`. No unresolved Rust-internal symbols leaked into dynsym. This proves
the archive's visibility/packaging approach works in a shared object with the
app's version script; it is **not** a substitute for linking the full app.

### 3.5 Source-level checks

- `git diff` source changes (excluding intentionally partial/unchanged upstream
  submodule checkouts):
  - `TMessagesProj/jni/jni.c`: 9 insertions, 257 deletions — original utilities
    JNI functions + headers removed; `JNI_OnLoad`/`JNI_OnUnload` kept (with
    `(void) reserved;` cleanup).
  - `TMessagesProj/jni/utilities.cpp`: 4 insertions, 32 deletions — moved to
    comment stub.
  - `TMessagesProj/jni/CMakeLists.txt`: 9 insertions, 1 deletion — import
    `trutilities` and add to `--whole-archive` group for `${NATIVE_LIB}`.
  - `TMessagesProj/jni/prebuild/build_all.sh`: 2 insertions — add
    `build_utilities_rust.sh`.
  - New files: `prebuild/build_utilities_rust.sh`,
    `prebuild/lib/<abi>/libtrutilities.a` (4 ABIs), `.gitignore`,
    `utilities-rs/{Cargo.toml,Cargo.lock,README.md}`,
    `utilities-rs/src/{lib,crypto,dirs,jni_bridge}.rs`,
    `utilities-rs/tests/jni/...` harness + reference oracle,
    `prebuild/include/UTILITIES_RUST_COMMITS`.
- `jni.c` and `utilities.cpp` pass host syntax-only compiles.
- `grep` confirms no remaining `Java_org_telegram_messenger_Utilities_*` C
  definitions in `jni.c`/`utilities.cpp` (no duplicate JNI definitions).
- Original `Utilities.java` is unmodified; native method signatures match the
  Rust exports tested in the host harness.

## 4. Reproducibility notes

- `SOURCE_DATE_EPOCH=1`, `TZ=UTC`, `LC_ALL=C`, `CARGO_INCREMENTAL=0` are set by
  the prebuild script; paths are remapped; debug info stripped; `.comment`
  removed; archive mode 0644 and deterministic metadata.
- The script is offline/locked (`--locked --offline`) using vendored/cached
  crates in `toolchain/cargo/registry` (Cargo.lock included).
- The script sets deterministic paths/metadata (`SOURCE_DATE_EPOCH=1`, `TZ=UTC`,
  `LC_ALL=C`, `CARGO_INCREMENTAL=0`, `--remap-path-prefix`, no debug info,
  stripped `.comment`); a clean rebuild should be compared for identical hashes
  before release.
- Full Android Gradle baseline is not reproducible yet on this host (below).

## 5. Baseline Android APK build: blockers and diagnosis

A complete unmodified upstream debug APK was **not** built here. This is an
honest status: Stage 3 remains incomplete, so no APK or end-to-end device
verification is claimed.

Specific blockers observed/inventory-confirmed:

1. **Host architecture mismatch for pinned toolchain:** host is `aarch64`
   (Android phone chroot). The repository pins NDK `27.2.12479018`; installed
   Android NDK packages for that release are x86_64 host prebuilts, so it cannot
   run here. The available arm64 NDK is `r31-beta1` (beta, different revision,
   minimum API 23; repo pinned build used NDK 27 / API 21 metadata on macOS).
   Mixing it with prebuilt archives built by NDK 27 can cause LTO bitcode/ABI
   link incompatibilities in the full build; only the isolated Rust archive
   link smoke test was verified.
2. **Missing build tools:** `cmake`, `ninja`, `make` are absent on the host and
   not present in `toolchain/android-sdk` (the SDK has only platform 36,
   build-tools 36.0.0, cmdline-tools, platform-tools). `TMessagesProj/build.gradle`
   requests CMake 3.22.1 and builds via externalNativeBuild; Android SDK CMake
   packages are commonly x86_64-only as well.
3. **Incomplete native source checkout:** large third-party submodules are
   partial/empty working trees (e.g., BoringSSL source tree absent from worktree;
   many C/C++ submodules not checked out), while `build_all.sh` expects full
   sources or prebuilt archives for BoringSSL/FFmpeg/TDLib/etc. Full prebuilt
   archives for other libs exist under `prebuild/lib`, but rebuilding/validating
   them requires full checkouts and the pinned NDK.
4. **Gradle/Maven/network and memory:** Gradle wrapper 9.9.2 / AGP 9.5.2 /
   Kotlin 2.2.10 dependencies must be downloaded; network is slow/flaky
   (observed DNS failures during rustup downloads). `gradle.properties` sets
   `org.gradle.jvmargs=-Xmx8g` on a 7.3 GiB RAM host, so it must be lowered
   (e.g., `-Xmx3g`) and Gradle builds serialized/daemon memory tuned.
5. **App configuration:** upstream README requires `google-services.json`,
   release keystore values, and filled `BuildVars.java`; debug build may reduce
   some needs, but full release/feature testing requires user-provided API IDs
   and keys. No credentials were invented.

Recommended path to finish Stage 3/6/10:

- Run on an x86_64 Linux build host (or obtain proper arm64 NDK 27.2.12479018
  + arm64 CMake/Ninja), initialize all submodules at their pinned commits,
  install CMake 3.22.1 + Ninja + JDK 17/21, lower Gradle heap, and use the
  user's `google-services.json`/`BuildVars.java`/release keystore for release.
- Build unmodified baseline first (`./gradlew :TMessagesProj:assembleDebug`),
  record APK hash/tests; then apply the migration patch, rebuild, run device
  tests and benchmarks.

## 6. Unverified claims intentionally not made

- No claim that the APK builds with this patch yet.
- No claim of on-device runtime equivalence or UI/feature verification yet.
- No claim of performance speedup; only host correctness tests and cross-builds
  have been executed.
- No claim that every upstream submodule/pin/working tree is pristine; partial
  submodule checkouts were used for analysis and are not part of the migration
  patch.
