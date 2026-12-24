# utilities-rs — Rust implementation of Telegram's `Utilities` JNI helpers

SPDX-License-Identifier: GPL-2.0-or-later

This crate is part of a gradual, source-compatible migration of the official
Telegram Android app (`DrKLO/Telegram`, GPL-2.0) to Rust. It replaces the native
implementations of all twelve `Java_org_telegram_messenger_Utilities_*` JNI
functions that previously lived in `TMessagesProj/jni/jni.c` and
`TMessagesProj/jni/utilities.cpp`. The Java API in
`TMessagesProj/src/main/java/org/telegram/messenger/Utilities.java` is unchanged.

## Migrated functions

| JNI symbol | Original C source | Behavior preserved |
| --- | --- | --- |
| `aesIgeEncryption` | `jni.c` / BoringSSL `AES_ige_encrypt` | AES-256-IGE over complete 16-byte blocks; trailing partial block untouched; IV is written back to the Java array; `offset` is ignored, as in the original. |
| `aesIgeEncryptionByteArray` | `jni.c` | Same IGE semantics for Java byte arrays; IV written back; `offset` ignored. |
| `aesCtrDecryption` | `jni.c` / BoringSSL `CRYPTO_ctr128_encrypt_ctr32` | Direct ByteBuffer; full 128-bit big-endian counter increment with 32-bit low-word wrap/carry; Java IV is not written back. |
| `aesCtrDecryptionByteArray` | `jni.c` | File-offset CTR: low 32 bits of the block index are placed in IV bytes 12..15 for the initial keystream block, and `(fileOffset + 15) / 16` for the continuing counter; does not write Java IV back. |
| `aesCbcEncryption` | `jni.c` / BoringSSL `AES_cbc_encrypt` | Direct ByteBuffer; original double-offset quirk is preserved (`buffer + offset`, then `+ offset` again inside the wrapper); Java IV is not written back. |
| `aesCbcEncryptionByteArray` | `jni.c` | Java byte array; complete 16-byte blocks; decrypt applies the original `(fileOffset + 15) / 16` IV tweak only when `fileOffset != 0`; `offset` ignored; Java IV not written back. |
| `pbkdf2` | `jni.c` / BoringSSL `PKCS5_PBKDF2_HMAC` + `EVP_sha512` | PBKDF2-HMAC-SHA512 with BoringSSL semantics, including `iterations == 0` performing one HMAC round and returning 0, and empty-destination behavior. |
| `getDirSize` | `jni.c` `listdir` | Recursive/non-recursive scan, original doc-type extension filtering (`.mp3/.m4a`, `.tgs/.webm`, `.tmp/.temp/.preload`), hidden-file skip, `stat` target size (symlinks are not traversed). |
| `clearDir` | `jni.c` `listdir` | Removes files by atime when non-zero, otherwise mtime, with the same filters and directory recursion semantics. |
| `getLastUsageFileTime` | `jni.c` | Returns atime when `> 316000000`, otherwise mtime; returns 0 when `stat` fails. |
| `readlink` | `utilities.cpp` | `readlink(2)` into a `PATH_MAX` buffer; returns Java `null` on failure (unchanged API). |
| `readlinkFd` | `utilities.cpp` | Reads `/proc/self/fd/<fd>`; returns Java `null` on failure. |

The directory wrappers additionally avoid the original C undefined behavior when
`stat` fails during `clearDir` (the C code read uninitialized `struct stat`
fields). Failing `stat` entries are left untouched instead.

## Deliberate JNI validation differences

The original C wrappers trusted lengths/offsets from Java and could read or write
out of bounds, dereference `NULL` pointers, or crash the process. The Rust
wrappers validate arguments and raise Java exceptions (`IllegalArgumentException`
or `NullPointerException`) for `null` arrays/strings/buffers, wrong key/IV
lengths, out-of-range offsets/lengths, and non-direct ByteBuffers. Valid calls
observe the same bytes, in-place mutations, return values, and Java IV
write-back behavior as the original implementation.

## Differential and unit testing

* `cargo test --offline` — 18 unit tests covering known-answer vectors, CTR
  carry/wrap, IGE/CBC partial-block handling, file-offset tweaks, PBKDF2 edge
  cases, directory filtering, symlink and timestamp behavior.
* `bash tests/jni/run_jni_tests.sh` — builds a host-JVM test harness and compares
  the Rust JNI library against a reference copy of the original C wrappers built
  with the host OpenSSL 3 library (`tests/jni/ref/ref_utilities.c`). The common
  transcript must match line-for-line; three extra Rust assertions verify the
  BoringSSL-specific PBKDF2 `iterations=0` behavior.

The C reference and Java harness mirror only the public native surface needed
for testing and are not compiled into the Android app.

## Android build and integration

`prebuild/build_utilities_rust.sh` cross-compiles this crate for all four ABIs
(`arm64-v8a`, `armeabi-v7a`, `x86`, `x86_64`) with the Android NDK and Rust
Android targets, prelinks each static archive with `ld.lld -r --whole-archive`,
and localizes every symbol except the twelve `Java_org_telegram_messenger_Utilities_*`
entry points (`llvm-objcopy --keep-global-symbol`). Outputs:

* `prebuild/lib/<abi>/libtrutilities.a`
* `prebuild/include/UTILITIES_RUST_COMMITS` (toolchain/source provenance)

`prebuild/build_all.sh` invokes the script. `jni/CMakeLists.txt` imports the
per-ABI archive as `trutilities` and links it into `tmessages.49` with
`-Wl,--whole-archive`, so `exports.map` exports the JNI symbols while all Rust
internals remain local.

## Toolchain note

The upstream repository pins Rust via `jni/rust-bundle/rust-toolchain.toml`; this
workspace built with Rust stable `1.100.1` (`RUSTUP_TOOLCHAIN=stable`) because the
pinned toolchain was not available offline. Android Rust targets `aarch64-linux-android`,
`armv7-linux-androideabi`, `i686-linux-android`, and `x86_64-linux-android` must
be installed. The NDK used here was `r31-beta1` (API 23+, the app's `minSdk`),
not the repository's pinned NDK 27.2.12479018; rebuild with the pinned NDK and
Rust toolchain for release artifacts.
