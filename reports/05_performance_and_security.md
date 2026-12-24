# 05 — Preliminary performance, correctness, and security assessment

This is a preliminary assessment for the migrated `Utilities` JNI component.
No on-device benchmarks or full APK runtime tests have been run yet; no
performance improvement numbers are claimed.

## 1. What changed

- Removed 12 C/C++ JNI implementations (AES-256 IGE/CTR/CBC, PBKDF2-HMAC-SHA512,
  `getDirSize`/`clearDir`/`getLastUsageFileTime`, `readlink`/`readlinkFd`) from
  `jni.c` and `utilities.cpp`.
- Added `TMessagesProj/jni/utilities-rs`, a safe-Rust implementation (1,185
  production lines, 525 unit-test lines) with a thin raw-JNI bridge using
  `jni-sys`/`libc` and RustCrypto `aes 0.8.4`, `sha2 0.10.9`, `hmac 0.12.1`,
  `pbkdf2 0.12.2` (pinned by `Cargo.lock`).
- No Java/Kotlin changes; native method names and signatures unchanged.
- C BoringSSL remains linked for the rest of the app; only these helpers use
  RustCrypto at runtime.

## 2. Performance considerations (hypotheses to benchmark)

### AES IGE/CTR/CBC on arm64-v8a
- `build_utilities_rust.sh` passes `--cfg aes_armv8` for `arm64-v8a`.
  `aes 0.8.4` has an ARMv8 Crypto Extensions backend with runtime HWCAP
  detection (`cpufeatures`) and software fallback. On devices with AES
  extensions, per-block throughput should be competitive, but it must be
  benchmarked against BoringSSL's assembly for IGE/CTR/CBC, including JNI copy
  overhead.
- On `armeabi-v7a` (32-bit ARM), the RustCrypto AES software fallback may be
  slower than BoringSSL's ARM assembly. No claim of parity; measurement and
  potential optimization are required if this path is hot.
- On x86/x86_64, `aes` uses AES-NI runtime detection, subject to same benchmark
  requirement.

### PBKDF2-HMAC-SHA512
- BoringSSL uses optimized SHA-512 assembly; RustCrypto `sha2` may or may not
  be slower on some ABIs. PBKDF2 is used in account/passcode derivation flows
  and is expected to be infrequent compared with media crypto, but latency
  should be measured for realistic iteration counts.
- Correctness (including BoringSSL `iterations=0` behavior) was prioritized over
  micro-optimization; no security/iteration parameters were changed.

### Directory operations and readlink
- Rust scans use `std::fs`/`libc` with the same filters, `stat` and `readlink`
  semantics. Extra allocations (`CString`, `PathBuf`, `Vec`) could add overhead
  on large directories. `clearDir`/`getDirSize` benchmarks on large cache trees
  are needed.
- `readlink`/`readlinkFd` use a 4096-byte stack/heap buffer per call; path length
  behavior matches the original `PATH_MAX` bound.

### JNI bridge overhead
- All functions keep the same argument/return types and direct-buffer/byte-array
  conventions. Rust copies Java arrays via `GetByteArrayElements` where the
  original did, and uses `GetByteArrayRegion` for read-only key/IV reads; copy
  overhead differences are expected to be small but unmeasured.
- Rust `panic = "abort"` and localized std mean no unwinding across JNI; failed
  validation raises Java exceptions safely.

### Benchmark plan (Stage 8)
On representative arm64-v8a, armeabi-v7a, x86_64, x86 devices/emulators:
1. AES-IGE/CTR/CBC encrypt/decrypt throughput (e.g., 64 B, 4 KB, 1 MB buffers;
   aligned and file-offset calls; direct ByteBuffer vs byte[]).
2. PBKDF2-HMAC-SHA512 latency for typical iteration counts.
3. `getDirSize`/`clearDir` on trees with thousands of files, symlinks, and
   docType filters.
4. `readlink`/`readlinkFd` loop.
5. Compare old C/BoringSSL objects vs new archive under identical conditions,
   record device SoC/ABI/Rust/NDK versions, and repeat to account for noise.
   Only then tune (SIMD, allocation reuse, buffer handling); never weaken crypto.

## 3. Correctness and behavior preservation

Verified via unit tests + host-JVM differential tests (see report 04):

- **AES-IGE:** AES-256, complete 16-byte blocks, trailing partial bytes
  untouched, IV updated/written back to Java array, `offset` ignored exactly as
  original.
- **AES-CTR direct:** 128-bit big-endian counter increment with low-32-bit wrap
  and carry into upper 96 bits (BoringSSL `ctr128_encrypt_ctr32` semantics);
  Java IV not written back.
- **AES-CTR file-offset:** constructs initial block counter from low 32 bits of
  `fileOffset / 16` and continuation counter from `(fileOffset + 15) / 16`; low
  counter offset `fileOffset % 16`; IV upper bytes preserved; Java IV unchanged.
- **AES-CBC:** complete 16-byte blocks; original decrypt file-offset IV tweak
  applies only when `fileOffset != 0`; Java IV not written back; direct-buffer
  entry preserves original double-offset quirk.
- **PBKDF2:** HMAC-SHA512, BoringSSL `iterations == 0` edge case (one round,
  return 0) and empty-destination behavior verified.
- **Directories:** hidden-file skip, exact case-insensitive extension filters
  (`.mp3/.m4a`, `.tgs/.webm`, `.tmp/.temp/.preload`), `stat` target sizes for
  symlinks (no traversal), atime `> 316000000` preference then mtime, same
  remove/recursion behavior.
- **Deliberate UB fixes:** if `stat` fails during `clearDir`, original C read
  uninitialized `struct stat` fields; Rust leaves the entry untouched.
  `getLastUsageFileTime` returns 0 on `stat` failure instead of uninitialized
  stack data. These are safety fixes for paths that were undefined behavior in C.
- **JNI input validation (deliberate robustness change):** null
  arrays/strings/buffers, wrong key/IV lengths, non-direct ByteBuffers, and
  out-of-range offsets/lengths now raise Java `NullPointerException` /
  `IllegalArgumentException` rather than causing native OOB access/crash. Valid
  call paths keep original behavior, including legacy quirks (ignored offsets,
  double offset, IV write-back differences).

## 4. Security assessment

### Improvements
- Memory-safe Rust implementation of cryptographic glue and directory handling
  removes manual pointer arithmetic and unchecked buffer bounds from these 12
  methods; JNI validation prevents malformed calls from corrupting process
  memory.
- Rust crate pinned with `Cargo.lock`; no dynamic code loading; all symbols
  except JNI entry points localized in the archive, reducing accidental symbol
  interposition.
- Cryptography uses established RustCrypto primitives with deterministic KATs
  and differential validation; no custom block cipher, hash, or PBKDF2 core.
- No authentication, encryption protocol, iteration count, or session logic was
  modified. Telegram server/protocol compatibility and account/session data
  formats are unaffected by this component.

### Remaining risks / follow-ups
- **Two crypto stacks:** RustCrypto crates now coexist with BoringSSL. Supply
  chain review/audit of RustCrypto versions (`aes`, `sha2`, `pbkdf2`, `hmac`,
  `subtle`, etc.), license notices, and vulnerability monitoring are needed.
  BoringSSL remains for TLS and other crypto.
- **Side-channel/constant-time properties:** RustCrypto AES/SHA implementations
  aim for constant-time behavior where relevant, hardware paths rely on CPU AES
  instructions, but this migration did not perform independent side-channel
  analysis. PBKDF2 is inherently CPU-intensive; timing behavior should be
  reviewed alongside original code.
- **Secret zeroization:** original C did not explicitly wipe key material either;
  Rust `Vec` buffers holding key/IV data are not guaranteed to be zeroized on
  drop. Follow-up should use `zeroize` for sensitive scratch buffers and consider
  minimizing copies from JNI arrays. Do not claim zeroization until implemented
  and tested.
- **Validation behavior change:** callers that previously relied on crashes/OOB
  (none should) will now see Java exceptions; app callers should be exercised in
  full feature tests.
- **Android runtime and full-APK security tests not yet executed:** JNI
  behavior on ART/Android 6+ devices, 16 KB page alignment in final APK,
  linker version-script behavior in the complete link, and crash handling still
  need verification.
- **Toolchain/provenance gap:** current archives were built with Rust 1.100.1
  and NDK r31-beta1 rather than the repository-pinned Rust 1.99.1/1.96.1 and NDK
  27.2.12479018; release artifacts must be rebuilt with pinned toolchains and
  reproducible-build checks.

## 5. Required tests before expanding migration

1. Full baseline + patched APK build in the pinned environment; APK diff to
   confirm only expected native/library changes.
2. Instrumented/on-device tests covering all `Utilities` callers: secret chat
   and media AES paths, cache cleanup/size, passcode/account PBKDF2, file/fd
   readlink, plus app smoke tests (auth with existing account/session, messaging,
   media upload/download, calls, widgets/wallet).
3. Fuzz JNI wrappers with invalid/edge args; run fuzz/regression for directory
   filters and symlink loops.
4. Crypto differential tests on Android against BoringSSL for all block/offset
   cases (including partial trailing data and CTR wrap) and PBKDF2 vectors.
5. Device benchmarks + memory/crash tests; verify no performance regression
   before migrating further components.
6. Add `zeroize` and review secret-handling; security review of dependency
   versions/licenses; update attribution/notice files if needed.
