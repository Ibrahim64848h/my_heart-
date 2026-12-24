# 02 — Architecture and dependency report

## 1. High-level layers

```
┌─────────────────────────────────────────────────────────────────────────┐
│ Android app / UI (Java 1.73M lines + Kotlin 4.6k lines)                 │
│  Activities, fragments, chat UI, media pickers, settings, services     │
│  org.telegram.ui.*, org.telegram.messenger.*                            │
├─────────────────────────────────────────────────────────────────────────┤
│ Messenger/network core (Java)                                           │
│  org.telegram.tgnet.* (Connections, TL serialization), MessagesController│
│  Java native declarations: 436 across 64 files                          │
├─────────────────────────────────────────────────────────────────────────┤
│ JNI border: libtmessages.49.so (C/C++ + Rust static archives)           │
│  jni.c (JNI_OnLoad hooks), TgNetWrapper.cpp, SqliteWrapper.cpp,         │
│  image.cpp, fast-edge.cpp, audio.c, webm_encoder.c, ffmpeg_jni.cc, ...  │
│  exports.map: global Java_*, JNI_OnLoad, JNI_OnUnload; local *          │
├─────────────────────────────────────────────────────────────────────────┤
│ Native libraries / engines                                              │
│  BoringSSL (TLS/AES etc.), TDLib, SQLite, FFmpeg, libvpx, dav1d,        │
│  openh264, opus/ogg/opusfile, WebRTC/tgcalls, rnnoise, libyuv,          │
│  sframe, boost-regex, absl, prisma grammar, ...                         │
│  Rust: libtgrust.a (tlottie, tinyasr, tinylid, mtproto-engine,          │
│         wallet-engine via gram-wallet, twidget client), libtwidget      │
│         (Nova/widget runtime)                                           │
└─────────────────────────────────────────────────────────────────────────┘
```

### Java/Kotlin responsibilities

- **UI and Android integration:** activities, fragments, custom views, Recycler
  views, theming, animations, input, notifications, services, permissions,
  media/audio/camera/voip UI. This layer depends directly on Android framework
  classes and cannot move to Rust without replacing the entire UI stack, which
  would violate the requirement to preserve the original UI/behavior.
- **State and business logic:** `MessagesController`, `MessagesStorage`,
  `ConnectionsManager`, download/upload managers, chat/media logic, secret
  chats, passcode/biometrics glue, wallet UI, widgets UI. Much of this is
  callback-driven and tightly coupled to Android `Handler`/`Looper`,
  `SharedPreferences`, SQLite cursors, and Java object lifetimes.
- **JNI calls:** 436 `native` declarations are spread across 64 Java files,
  including image filters, audio processing, codec helpers, WebRTC/voip,
  SQLite, networking (`tgnet`), `Utilities` crypto/directory/readlink helpers,
  and widget/wallet entry points.

### Native C/C++ responsibilities

- **tgnet** (`TgNetWrapper.cpp` + JNI callbacks): networking/TL serialization
  surfaces and JNI glue to Java `ConnectionsManager`.
- **SQLite bridge** (`SqliteWrapper.cpp`, `sqlite` submodule): database access
  used by Java `SQLiteDatabase`.
- **Media/codecs and image processing:** `image.cpp`, `fast-edge.cpp`,
  `gifvideo.cpp`, `webm_encoder.c`, `audio.c`, `secureid_ocr.cpp`,
  `ffmpeg_jni.cc` plus FFmpeg, libvpx, dav1d, openh264, opus/ogg/opusfile,
  libyuv, WebP/other codecs.
- **VoIP:** `tgcalls`/WebRTC plus `libsrtp`, `rnnoise`, `voipandroid`,
  `voip`/WebRTC JNI hooks.
- **Crypto/TLS:** BoringSSL (AES, SHA, TLS, random, etc.) used broadly across
  Java via helpers and natively. The migrated `Utilities` AES/PBKDF2 functions
  previously called BoringSSL APIs; the rest of BoringSSL remains in the app.
- **Text/ML/other:** boost-regex, absl, sframe, prisma grammars,
  fast-edge/genann for OCR/edge detection, and related helpers.

### Existing Rust components

- `libtgrust.a` (static, per ABI; symbol-localized prelink) exposes C ABI
  functions consumed by C/C++/JNI:
  - `tlottie_*` — Lottie animation native library via C API (used from Java via
    `lottie.cpp`/JNI).
  - `tinyasr_*` — on-device ASR via C API (`tinyasr_jni.c`).
  - `tinylid_*` — language identification via C API (`tinylid_jni.c`).
  - `mt_*` — MTProto engine C ABI (`mtproto-ffi`), potentially replacing
    Java-side protocol logic incrementally.
  - `twc_*` — Twidget client C ABI.
  - `uniffi_*` / `ffi_wallet_*` / `ffi_gram_*` — TON wallet engine bindings via
    C++ bridge (`build_wallet_engine.sh`, `gram_wallet.cpp`).
- `libtwidget_rust` — separate shared library built from the `twidget` Rust
  workspace for the isolated widget-engine process.
- New `libtrutilities.a` — static Rust archive built by
  `prebuild/build_utilities_rust.sh`; exports **exactly** 12
  `Java_org_telegram_messenger_Utilities_*` JNI symbols global, all other Rust
  symbols localized. Linked with `--whole-archive` into `tmessages.49`.

## 2. Dependency/link graph for the new Rust component

```
Java Utilities.java (unchanged public/private static native API)
        │ JNI by symbol name (exports.map keeps Java_* global)
        ▼
libtmessages.49.so  (CMake target ${NATIVE_LIB})
  ├─ jni.c             : JNI_OnLoad/Unload -> videoOnJNILoad,
  │                      registerNativeTgNetFunctions, ffmpegOnJNILoad, tgvoipOnJNILoad
  ├─ utilities.cpp     : stub comment (kept in source list)
  ├─ --whole-archive trutilities (prebuild/lib/<abi>/libtrutilities.a)
  │     └─ utilities-rs crate (release, panic=abort, LTO on)
  │           ├─ aes 0.8.4 / cipher / crypto-common / subtle / typenum
  │           ├─ sha2 0.10.9 / hmac 0.12.1 / digest / block-buffer
  │           ├─ pbkdf2 0.12.2
  │           ├─ jni-sys / jni-sys-macros
  │           ├─ libc 0.2.192
  │           └─ cpufeatures 0.2.17 (runtime AES HWCAP detection)
  ├─ --whole-archive rnnoise openh264 voipandroid -Wl,--no-whole-archive
  ├─ webrtc_absl, tgcalls, tgcalls_tp, tgnet, crypto (BoringSSL), tgrust, ...
  └─ .so runtime deps observed in smoke test: libdl.so, libc.so
```

Notes:

- `utilities-rs` is **independent** of `libtgrust.a`: it does not link or
  re-export any of the older Rust crates, so symbol localization prevents
  collisions between its Rust std/core/alloc and the bundle's copy.
- The Rust crate uses RustCrypto implementations for AES/SHA-512/PBKDF2, not
  BoringSSL at runtime. BoringSSL remains linked for other app code. Exact
  behavior at the JNI boundary was validated against BoringSSL/OpenSSL semantics
  (see report 04/05).
- CMake adds `trutilities` as an imported static library using
  `prebuild/lib/${ANDROID_ABI}/libtrutilities.a` and adds it to the existing
  `--whole-archive` group for `${NATIVE_LIB}`. `exports.map` still hides all
  non-`Java_*` symbols.

## 3. Compatibility-critical constraints

1. **Java API and JNI names:** all 12 native method names/signatures stay
   identical to `org.telegram.messenger.Utilities.java`; no Java callers change.
2. **Byte-for-byte semantics:** in-place buffer encryption/decryption, IV
   write-back rules (only IGE writes back Java IV), ignored offset quirks where
   present, CTR 128-bit counter behavior, CBC complete-block behavior and
   file-offset IV tweak, PBKDF2 BoringSSL edge cases, directory filter/stat/
   symlink/time behavior.
3. **ABI coverage:** all four release ABIs must have archives with matching
   symbol/visibility rules and Android API 23 compatibility.
4. **JNI exception/behavior boundary:** valid paths must behave identically;
   invalid inputs now raise Java exceptions instead of crashing/corrupting
   memory (documented deliberate robustness improvement).
5. **Android UI/lifecycle and protocol:** no replacement of Java UI, no fake
   messages/auth, no protocol changes; TDLib/MTProto server compatibility is
   unchanged by this component.
6. **Licensing/attribution:** original repo is GPL-2.0; new Rust files carry
   `SPDX-License-Identifier: GPL-2.0-or-later` and preserve original comments/
   attribution where code was ported. No functionality was invented or removed.
7. **Native toolchain compatibility:** pinned NDK/Rust/Gradle/CMake versions
   and prebuilt archives must remain link-compatible; this migration adds a new
   prebuilt archive built by its own script, with provenance recorded.

## 4. Dependency risks / observations

- RustCrypto crates add a second crypto implementation alongside BoringSSL. This
  is acceptable only with strong KAT/differential testing and review; moving
  BoringSSL TLS itself to Rust is out of scope and would be high risk.
- The existing `libtgrust.a` uses a different Rust toolchain pin (`1.99.1` for
  the bundle vs `1.96.1` in some leaf crates). This workspace used `1.100.1` for
  the new crate; release builds should use one documented pinned toolchain.
- The official prebuilt libraries include areas with hand-written assembly
  (FFmpeg, libvpx, dav1d, openh264, WebRTC, BoringSSL) where Rust migration
  would risk performance and ABI regressions.
- The app has heavy Java callback surfaces (JNI upcalls, Android framework
  objects). Pure-Rust ports must keep a thin JNI glue layer and preserve
  threading/looper/object-lifetime rules.
- Full APK build requires complete submodule checkouts and x86_64-compatible
  Android build tooling; current host is arm64 and has only partial checkouts.
