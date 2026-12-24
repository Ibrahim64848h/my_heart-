//! Rust migration of the native JNI utilities in `TMessagesProj/jni/jni.c` and
//! `TMessagesProj/jni/utilities.cpp` (AES-IGE/CTR/CBC, PBKDF2-HMAC-SHA512, directory scans,
//! readlink). The Java API in `org.telegram.messenger.Utilities` is unchanged.
//!
//! This crate is licensed GPL-2.0-or-later, like the Telegram Android sources it is derived from.
//! The cryptographic primitives come from the RustCrypto crates (`aes`, `pbkdf2`, `sha2`); the mode
//! wrappers reproduce the byte-for-byte behaviour of the OpenSSL/BoringSSL low-level functions the
//! original C code called.

pub mod crypto;
pub mod dirs;
mod jni_bridge;
