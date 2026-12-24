# 01 — Source inventory and provenance

## 1. Upstream repositories

| Repository | Location in workspace | Commit | Date / subject | License |
| --- | --- | --- | --- | --- |
| `https://github.com/DrKLO/Telegram` | `upstream/Telegram` | `4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7` | 2026-12-08 — `update to 13.4.6 (7421)` | GPL-2.0 |
| `https://github.com/tdlib/td` (standalone reference clone) | `upstream/td` | `efc8bd090f5e26358dab9019714202c79ce5723e` | 2026-12-21 — `Fix URL of text-only links in legacy Markdown parsing.` | Boost Software License 1.0 (TDLib) |

The full Telegram git history is preserved; the working tree is modified in place
for the migration and new files are added under `TMessagesProj/jni/utilities-rs`.
The TDLib clone is an independent shallow reference checkout used for
architecture analysis; the app's own TDLib submodule pin is recorded below.

### Pinned submodules relevant to native/Rust analysis

`git ls-tree HEAD` gitlinks (authoritative pins):

| Submodule path | Pinned commit |
| --- | --- |
| `TMessagesProj/jni/tlottie` | `59164037c284f877c75b9b791d2cdd098b4352a9` |
| `TMessagesProj/jni/tinyasr` | `70dc7786290e6481693242ab9f296b6e446576e1` |
| `TMessagesProj/jni/tinylid` | `5fea3f090665ecec763589a5b1c5af43595e3e6d` |
| `TMessagesProj/jni/mtproto-engine` | `0ba93d87ea300178ad8d2c0f6acdf636163d0000` |
| `TMessagesProj/jni/wallet-engine` | `5c65e47cb8d68727c20d89382d0bc51292486b9a` |
| `TMessagesProj/jni/twidget/twidget` | `fc24c4ebaf8cbdf4ffb4efa9b5ef2fbe504c11f4` |
| `TMessagesProj/jni/twidget/nova-safe` | `a0d05eaabffd719627c9e7304604d60af04acb32` |
| `TMessagesProj/jni/twidget/widget-sandbox` | `e4601ae1873e5421d46eb4020124241531460adf` |
| `TMessagesProj/jni/third_party/boringssl` | `3dc4b63808921e914a3fb1fa61869abc3938781b` |
| `TMessagesProj_Modules/jlatexmath` | `7f5bf74af829081093b01155dbdd85acd2ee7c90` |

All 28 gitlinks were fetched into the local Git object store
(`--filter=blob:none --depth=1`) to inspect their pinned trees. Several large
C/C++ submodules are intentionally not fully checked out in the working tree
(partial checkout), so this workspace is **not** a complete Android build tree.
`reports/data_submodules.json` records pinned-tree file/extension counts for all
28 submodules; `reports/submodule_clone.log` records the fetch activity.

Aggregate pinned submodule inventory (from `data_submodules.json`):
**28 submodules, 51,298 files**, including **1,574 `.rs` files**, 6,649 `.h`,
4,760 `.c`, 4,508 `.cc`, and 1,337 `.cpp` files.

## 2. Main repository source inventory

Counts from tracked files at `HEAD` (`git ls-files`), lines measured by byte
newline count:

| Category | Files | Lines | Bytes |
| --- | ---: | ---: | ---: |
| Java (`.java`) | 2,581 | 1,729,327 | 79,524,760 |
| Kotlin (`.kt`) | 35 | 4,649 | 190,427 |
| C (`.c`) | 36 | 37,407 | 1,194,681 |
| C++ (`.cpp`/`.cc`) | 84 | 49,932 | 1,907,147 |
| C/C++ headers (`.h`/`.hpp`) | 353 | 95,735 | 3,907,535 |
| Rust in main repo, pre-existing (13 files) | 13 | 3,964 | 155,619 |
| XML | 695 | 34,379 | 3,125,753 |
| Gradle | 9 | 1,233 | 38,741 |
| Python | 12 | 2,825 | 111,535 |
| Shell | 18 | 3,163 | 113,997 |

New migration crate `TMessagesProj/jni/utilities-rs` (currently untracked):
**4 Rust source files, 1,710 lines** (1,185 production lines + 525 lines of
in-crate unit tests), plus a host-JVM differential test harness
(`tests/jni/`) and README.

Java/Kotlin source dominates (~1.734M lines) and mostly consists of Android
UI, Telegram API/MTProto client logic, media handling, and messenger features.
C/C++ in the main repo is small compared with the third-party native submodules
and is largely JNI glue/imaging helpers plus third-party source under
`TMessagesProj/jni`. Native methods are declared in **436 `native` declarations
across 64 Java files** (a broad upper bound that includes Android framework
overrides and methods implemented across modules).

## 3. Existing official Rust code (upstream baseline)

The official upstream already ships substantial Rust, mostly as focused engines
or libraries. Checked-out Rust line/file counts (excluding `target` and test
build output; generated/vendored third-party code inside submodules is included
in these counts):

| Component | Files (`.rs`) | Lines | Upstream pin | Role |
| --- | ---: | ---: | --- | --- |
| `twidget` (incl. `nova-safe`, `twidget`, `widget-sandbox`) | 993 | 625,585 | `fc24c4e` / `a0d05ea` / `e4601ae` | Widget runtime/compiler sandbox, Nova JS engine/VM, widget rendering; vendored crates such as `oxc` account for part of the line count. Linked via `twidget/client` into `libtgrust.a` and separate `twidget` shared library. |
| `mtproto-engine` | 216 | 85,553 | `0ba93d8` | MTProto engine and `mtproto-ffi` C ABI. |
| `wallet-engine` (incl. vendored Rust deps) | 285 | 72,564 | `5c65e47` | TON wallet engine + UniFFI/bindings; C++ bridge via `gram-wallet`. |
| `tlottie` | 68 | 27,977 | `5916403` | Lottie animation engine (C API). |
| `tinyasr` | 16 | 11,523 | `70dc778` | On-device speech recognition (C API). |
| `tinylid` | 5 | 1,255 | `5fea3f0` | Language identification (C API). |
| `gram-wallet` | 2 | 630 | main repo | Wallet JNI/UniFFI bridge. |
| **Subtotal upstream Rust** | **1,585** | **825,087** | | |
| `utilities-rs` (this migration) | 4 | 1,710 | new/uncommitted | Migrated `Utilities` JNI helpers. |

(Counts of checked-out files can differ by generated files or separate test
crates; pinned-tree `.rs` count in `data_submodules.json` is 1,574 before the
new crate.)

The existing Rust is **not** a migration of Java app logic performed by this
project. It is official upstream code already used for isolated subsystems, and
much of it is vendored/third-party Rust. It must not be double-counted as
"migrated" work.

### How upstream Rust is built/linked today

- `TMessagesProj/jni/rust-bundle/Cargo.toml` aggregates `tlottie`, `tinyasr`,
  `tinylid`, `gram-wallet` (which depends on `wallet-engine`), `mtproto-ffi`,
  and `twidget_client` into one `staticlib` `tgrust` with fat LTO and
  `panic = "abort"`.
- `prebuild/build_rust_bundle.sh` cross-compiles per ABI and prelinks all Rust
  objects into one `tgrust.o` via `ld.lld -r --whole-archive`, then hides every
  global except selected C ABI prefixes (`tlottie_*`, `tinyasr_*`, `tinylid_*`,
  `mt_*`, `twc_*`, `uniffi_*`, `UNIFFI_*`, `ffi_wallet_*`, `ffi_gram_*`).
- `prebuild/lib/<abi>/libtgrust.a` is imported in `jni/CMakeLists.txt` as
  `tgrust` and linked into `tgnet`/`tmessages.49`.
- The widget engine's shared library is built by `prebuild/build_twidget_rust.sh`
  separately.
- The checked-in prebuilt metadata `prebuild/include/RUST_BUNDLE_COMMITS` names
  `rustc=1.99.1` for the committed archives, matching
  `rust-bundle/rust-toolchain.toml` (`channel = "1.99.1"`, all four Android
  targets). Several leaf crates (`gram-wallet`, `mtproto-engine`,
  `wallet-engine`) pin `1.96.1`. Neither pinned toolchain was installed in this
  offline workspace; the new crate was built with stable `1.100.1`.

## 4. Native/JNI entry surface of the migrated component

Original implementations removed:

| File | Original file lines | Migrated block | Migrated functions |
| --- | ---: | --- | --- |
| `TMessagesProj/jni/jni.c` | 292 | utilities block lines 49–292 (244 lines) | 10 `Java_org_telegram_messenger_Utilities_*` functions: IGE (2), CTR (2), CBC (2), PBKDF2, `getDirSize`, `getLastUsageFileTime`, `clearDir` |
| `TMessagesProj/jni/utilities.cpp` | 32 | all | `readlink`, `readlinkFd` |
| **Total** | **324** | **276 lines of target functions** | **12 JNI methods** |

`jni.c` retains only its header comment/includes and `JNI_OnLoad`/`JNI_OnUnload`
load hooks (44 lines). `utilities.cpp` is now a 4-line comment stub retained so
existing source lists stay valid. No Java/Kotlin source was changed.

## 5. Build system summary

| Setting | Upstream value |
| --- | --- |
| Gradle wrapper | 9.9.2 |
| Android Gradle Plugin | 9.5.2 |
| Kotlin Gradle plugin | 2.2.10 |
| `compileSdk` / build tools | 36 / 36.0.0 |
| `minSdk` | 23 |
| `targetSdk` | (per flavor/build config in `TMessagesProj/build.gradle`) |
| NDK pin | 27.2.12479018 |
| CMake requested | 3.22.1; targets `tmessages.49`, `twidget` |
| STL / platform arguments | `-DANDROID_STL=c++_static`, `-DANDROID_PLATFORM=android-23` |
| ABIs | `arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86` |
| Native output | `libtmessages.49.so` with `exports.map` exporting only `Java_*`, `JNI_OnLoad`, `JNI_OnUnload`; 16 KB page-size link flags |
| Prebuilt archives | `prebuild/lib/<abi>/` static libraries built by `prebuild/build_all.sh`: BoringSSL, openh264, opus, libvpx, dav1d, ffmpeg, `libtgrust.a`, wallet engine, TDLib, SQLite, `libtwidget_rust`, plus the new `libtrutilities.a`. |

The upstream README additionally requires Android Studio 2025.1.4, NDK
27.2.12479018, SDK 36, a Firebase `google-services.json`, and filled
`BuildVars.java`/keystore values for release builds.
