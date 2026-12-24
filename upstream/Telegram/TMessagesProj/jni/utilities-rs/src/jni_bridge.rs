// SPDX-License-Identifier: GPL-2.0-or-later
//! Raw JNI entry points for the functions previously implemented in
//! `TMessagesProj/jni/jni.c` and `TMessagesProj/jni/utilities.cpp`.
//!
//! The exported symbol names and C signatures are unchanged so the Java declarations in
//! `org.telegram.messenger.Utilities` resolve through the JVM's normal `Java_*` lookup. Only the
//! JNI function table is used here, matching the original `GetByteArrayElements` /
//! `ReleaseByteArrayElements`, `GetDirectBufferAddress`, `GetStringUTFChars` and `NewStringUTF`
//! behaviour.

#![allow(non_snake_case)]

use std::ffi::{CStr, CString, OsStr};
use std::os::raw::c_char;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::slice;

use jni_sys::*;

use crate::crypto;
use crate::dirs;

const MSG_KEY: &CStr = c"AES key must be at least 32 bytes";
const MSG_IV16: &CStr = c"IV must be at least 16 bytes";
const MSG_IV32: &CStr = c"IV must be at least 32 bytes";
const MSG_OFFSET: &CStr = c"offset must be non-negative";
const MSG_LENGTH: &CStr = c"length must be non-negative";
const MSG_FILE_OFFSET: &CStr = c"file offset must be non-negative";
const MSG_BUFFER: &CStr = c"buffer must not be null";
const MSG_BUFFER_BOUNDS: &CStr = c"buffer bounds are out of range";
const MSG_DIRECT_BUFFER: &CStr = c"buffer must be a direct ByteBuffer";
const MSG_BAD_ARRAY: &CStr = c"array length is invalid";

#[derive(Clone, Copy)]
enum JniError {
    Illegal(&'static CStr),
    Null(&'static CStr),
    OutOfMemory,
}

macro_rules! jni_vt {
    ($env:expr, $name:ident) => {
        (*(*$env))
            .$name
            .expect(concat!("JNI vtable entry ", stringify!($name), " is unavailable"))
    };
}

unsafe fn throw_error(env: *mut JNIEnv, error: JniError) {
    let (class, message) = match error {
        JniError::Illegal(message) => (c"java/lang/IllegalArgumentException", message),
        JniError::Null(message) => (c"java/lang/NullPointerException", message),
        JniError::OutOfMemory => (c"java/lang/OutOfMemoryError", c"native allocation failed"),
    };
    unsafe {
        let find_class = jni_vt!(env, FindClass);
        let class_ref = find_class(env, class.as_ptr());
        if !class_ref.is_null() {
            let throw_new = jni_vt!(env, ThrowNew);
            let _ = throw_new(env, class_ref, message.as_ptr());
        }
    }
}

fn finish_void(env: *mut JNIEnv, result: Result<(), JniError>) {
    if let Err(error) = result {
        unsafe { throw_error(env, error) };
    }
}

fn finish_jint(env: *mut JNIEnv, result: Result<jint, JniError>) -> jint {
    match result {
        Ok(value) => value,
        Err(error) => {
            unsafe { throw_error(env, error) };
            0
        }
    }
}

fn finish_jlong(env: *mut JNIEnv, result: Result<jlong, JniError>) -> jlong {
    match result {
        Ok(value) => value,
        Err(error) => {
            unsafe { throw_error(env, error) };
            0
        }
    }
}

fn map_crypto(error: crypto::CryptoError) -> JniError {
    match error {
        crypto::CryptoError::BadKeyLength => JniError::Illegal(MSG_KEY),
        crypto::CryptoError::BadIvLength => JniError::Illegal(MSG_IV32),
    }
}

#[inline]
fn empty_mut_slice<'a>() -> &'a mut [u8] {
    // A zero-length slice has no elements to alias; dangling is correctly aligned for u8.
    unsafe { slice::from_raw_parts_mut(NonNull::<u8>::dangling().as_ptr(), 0) }
}

unsafe fn array_len(
    env: *mut JNIEnv,
    array: jbyteArray,
    null_message: &'static CStr,
) -> Result<usize, JniError> {
    if array.is_null() {
        return Err(JniError::Null(null_message));
    }
    let length = unsafe {
        let get_length = jni_vt!(env, GetArrayLength);
        get_length(env, array as jarray)
    };
    if length < 0 {
        return Err(JniError::Illegal(MSG_BAD_ARRAY));
    }
    Ok(length as usize)
}

unsafe fn read_prefix<const N: usize>(
    env: *mut JNIEnv,
    array: jbyteArray,
    message: &'static CStr,
) -> Result<[u8; N], JniError> {
    let length = unsafe { array_len(env, array, message)? };
    if length < N {
        return Err(JniError::Illegal(message));
    }
    let mut out = [0u8; N];
    unsafe {
        let get_region = jni_vt!(env, GetByteArrayRegion);
        get_region(
            env,
            array,
            0,
            N as jsize,
            out.as_mut_ptr().cast::<jbyte>(),
        );
    }
    Ok(out)
}

unsafe fn write_prefix<const N: usize>(
    env: *mut JNIEnv,
    array: jbyteArray,
    data: &[u8; N],
    message: &'static CStr,
) -> Result<(), JniError> {
    let length = unsafe { array_len(env, array, message)? };
    if length < N {
        return Err(JniError::Illegal(message));
    }
    unsafe {
        let set_region = jni_vt!(env, SetByteArrayRegion);
        set_region(
            env,
            array,
            0,
            N as jsize,
            data.as_ptr().cast::<jbyte>(),
        );
    }
    Ok(())
}

unsafe fn read_byte_array(
    env: *mut JNIEnv,
    array: jbyteArray,
    message: &'static CStr,
) -> Result<Vec<u8>, JniError> {
    let length = unsafe { array_len(env, array, message)? };
    if length == 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    out.try_reserve_exact(length)
        .map_err(|_| JniError::OutOfMemory)?;
    out.resize(length, 0u8);
    unsafe {
        let get_region = jni_vt!(env, GetByteArrayRegion);
        get_region(
            env,
            array,
            0,
            length as jsize,
            out.as_mut_ptr().cast::<jbyte>(),
        );
    }
    Ok(out)
}

/// Owns a `GetByteArrayElements` buffer and releases it with copy-back mode (`mode = 0`) on drop.
struct ByteArrayElements {
    env: *mut JNIEnv,
    array: jbyteArray,
    ptr: *mut jbyte,
    len: usize,
    active: bool,
}

impl ByteArrayElements {
    unsafe fn acquire(
        env: *mut JNIEnv,
        array: jbyteArray,
        message: &'static CStr,
    ) -> Result<Self, JniError> {
        let len = unsafe { array_len(env, array, message)? };
        if len == 0 {
            return Ok(Self {
                env,
                array,
                ptr: ptr::null_mut(),
                len,
                active: false,
            });
        }
        let ptr = unsafe {
            let get_elements = jni_vt!(env, GetByteArrayElements);
            get_elements(env, array, ptr::null_mut())
        };
        if ptr.is_null() {
            return Err(JniError::OutOfMemory);
        }
        Ok(Self {
            env,
            array,
            ptr,
            len,
            active: true,
        })
    }

    fn len(&self) -> usize {
        self.len
    }

    /// Returns a mutable view of `[start, start + len)` within the pinned byte array.
    ///
    /// # Safety
    /// The caller must ensure this guard is still alive and that no other reference aliases the
    /// returned region for its lifetime.
    unsafe fn slice_mut(&mut self, start: usize, len: usize) -> &mut [u8] {
        debug_assert!(start.checked_add(len).is_some_and(|end| end <= self.len));
        if len == 0 {
            return empty_mut_slice();
        }
        unsafe {
            slice::from_raw_parts_mut(self.ptr.add(start).cast::<u8>(), len)
        }
    }
}

impl Drop for ByteArrayElements {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                let release = jni_vt!(self.env, ReleaseByteArrayElements);
                release(self.env, self.array, self.ptr, 0);
            }
        }
    }
}

struct DirectBuffer {
    ptr: *mut u8,
    capacity: usize,
}

unsafe fn direct_buffer(env: *mut JNIEnv, buffer: jobject) -> Result<DirectBuffer, JniError> {
    if buffer.is_null() {
        return Err(JniError::Null(MSG_BUFFER));
    }
    let (ptr, capacity) = unsafe {
        let get_address = jni_vt!(env, GetDirectBufferAddress);
        let get_capacity = jni_vt!(env, GetDirectBufferCapacity);
        (get_address(env, buffer), get_capacity(env, buffer))
    };
    if capacity < 0 {
        return Err(JniError::Illegal(MSG_DIRECT_BUFFER));
    }
    let capacity = capacity as usize;
    if capacity > 0 && ptr.is_null() {
        return Err(JniError::Illegal(MSG_DIRECT_BUFFER));
    }
    Ok(DirectBuffer {
        ptr: ptr.cast::<u8>(),
        capacity,
    })
}

impl DirectBuffer {
    /// # Safety
    /// The caller must ensure this buffer is alive and not accessed through another reference while
    /// the returned slice is in use.
    unsafe fn slice_mut(&mut self, offset: usize, len: usize) -> Result<&mut [u8], JniError> {
        let end = offset
            .checked_add(len)
            .ok_or(JniError::Illegal(MSG_BUFFER_BOUNDS))?;
        if end > self.capacity {
            return Err(JniError::Illegal(MSG_BUFFER_BOUNDS));
        }
        if len == 0 {
            return Ok(empty_mut_slice());
        }
        if self.ptr.is_null() {
            return Err(JniError::Illegal(MSG_DIRECT_BUFFER));
        }
        unsafe { Ok(slice::from_raw_parts_mut(self.ptr.add(offset), len)) }
    }
}

fn nonneg_i32(value: jint, message: &'static CStr) -> Result<usize, JniError> {
    if value < 0 {
        Err(JniError::Illegal(message))
    } else {
        Ok(value as usize)
    }
}

fn nonneg_jlong(value: jlong, message: &'static CStr) -> Result<usize, JniError> {
    if value < 0 {
        return Err(JniError::Illegal(message));
    }
    usize::try_from(value).map_err(|_| JniError::Illegal(message))
}

unsafe fn with_java_string<R>(
    env: *mut JNIEnv,
    string: jstring,
    f: impl FnOnce(*const c_char) -> R,
) -> Option<R> {
    if string.is_null() {
        return None;
    }
    let mut is_copy: jboolean = 0;
    let chars = unsafe {
        let get_chars = jni_vt!(env, GetStringUTFChars);
        get_chars(env, string, &mut is_copy)
    };
    if chars.is_null() {
        return None;
    }
    struct Release {
        env: *mut JNIEnv,
        string: jstring,
        chars: *const c_char,
    }
    impl Drop for Release {
        fn drop(&mut self) {
            unsafe {
                let release = jni_vt!(self.env, ReleaseStringUTFChars);
                release(self.env, self.string, self.chars);
            }
        }
    }
    let _release = Release { env, string, chars };
    Some(f(chars))
}

unsafe fn with_path<R>(env: *mut JNIEnv, string: jstring, f: impl FnOnce(&Path) -> R) -> Option<R> {
    unsafe {
        with_java_string(env, string, |chars| {
            let bytes = CStr::from_ptr(chars).to_bytes();
            let path = Path::new(OsStr::from_bytes(bytes));
            f(path)
        })
    }
}

fn string_from_raw(env: *mut JNIEnv, buf: &[u8]) -> jstring {
    unsafe {
        let new_string = jni_vt!(env, NewStringUTF);
        new_string(env, buf.as_ptr().cast::<c_char>())
    }
}

// ---------------------------------------------------------------------------------------------
// Crypto JNI entry points
// ---------------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_aesIgeEncryption(
    env: *mut JNIEnv,
    _class: jclass,
    buffer: jobject,
    key: jbyteArray,
    iv: jbyteArray,
    encrypt: jboolean,
    offset: jint,
    length: jint,
) {
    let result = (|| -> Result<(), JniError> {
        let key = unsafe { read_prefix::<32>(env, key, MSG_KEY)? };
        let mut iv_bytes = unsafe { read_prefix::<32>(env, iv, MSG_IV32)? };
        let offset = nonneg_i32(offset, MSG_OFFSET)?;
        let length = nonneg_i32(length, MSG_LENGTH)?;
        let mut buffer = unsafe { direct_buffer(env, buffer)? };
        let data = unsafe { buffer.slice_mut(offset, length)? };
        if encrypt != 0 {
            crypto::aes_ige_encrypt(data, &key, &mut iv_bytes).map_err(map_crypto)?;
        } else {
            crypto::aes_ige_decrypt(data, &key, &mut iv_bytes).map_err(map_crypto)?;
        }
        unsafe { write_prefix::<32>(env, iv, &iv_bytes, MSG_IV32) }?;
        Ok(())
    })();
    finish_void(env, result);
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_aesIgeEncryptionByteArray(
    env: *mut JNIEnv,
    _class: jclass,
    buffer: jbyteArray,
    key: jbyteArray,
    iv: jbyteArray,
    encrypt: jboolean,
    _offset: jint,
    length: jint,
) {
    let result = (|| -> Result<(), JniError> {
        let key = unsafe { read_prefix::<32>(env, key, MSG_KEY)? };
        let mut iv_bytes = unsafe { read_prefix::<32>(env, iv, MSG_IV32)? };
        let length = nonneg_i32(length, MSG_LENGTH)?;
        let mut buffer = unsafe { ByteArrayElements::acquire(env, buffer, MSG_BUFFER)? };
        if length > buffer.len() {
            return Err(JniError::Illegal(MSG_BUFFER_BOUNDS));
        }
        {
            // The original JNI function ignores its `offset` parameter for byte arrays.
            let data = unsafe { buffer.slice_mut(0, length) };
            if encrypt != 0 {
                crypto::aes_ige_encrypt(data, &key, &mut iv_bytes).map_err(map_crypto)?;
            } else {
                crypto::aes_ige_decrypt(data, &key, &mut iv_bytes).map_err(map_crypto)?;
            }
        }
        drop(buffer);
        unsafe { write_prefix::<32>(env, iv, &iv_bytes, MSG_IV32) }?;
        Ok(())
    })();
    finish_void(env, result);
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_pbkdf2(
    env: *mut JNIEnv,
    _class: jclass,
    password: jbyteArray,
    salt: jbyteArray,
    dst: jbyteArray,
    iterations: jint,
) -> jint {
    let result = (|| -> Result<jint, JniError> {
        let password = unsafe { read_byte_array(env, password, MSG_BUFFER)? };
        let salt = unsafe { read_byte_array(env, salt, MSG_BUFFER)? };
        let mut dst = unsafe { ByteArrayElements::acquire(env, dst, MSG_BUFFER)? };
        let dst_len = dst.len();
        let ok = if dst_len == 0 {
            crypto::pbkdf2_hmac_sha512(&password, &salt, iterations as u32, empty_mut_slice())
        } else {
            let dst_slice = unsafe { dst.slice_mut(0, dst_len) };
            crypto::pbkdf2_hmac_sha512(&password, &salt, iterations as u32, dst_slice)
        };
        Ok(if ok { 1 } else { 0 })
    })();
    finish_jint(env, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_aesCtrDecryption(
    env: *mut JNIEnv,
    _class: jclass,
    buffer: jobject,
    key: jbyteArray,
    iv: jbyteArray,
    offset: jint,
    length: jint,
) {
    let result = (|| -> Result<(), JniError> {
        let key = unsafe { read_prefix::<32>(env, key, MSG_KEY)? };
        let iv = unsafe { read_prefix::<16>(env, iv, MSG_IV16)? };
        let offset = nonneg_i32(offset, MSG_OFFSET)?;
        let length = nonneg_i32(length, MSG_LENGTH)?;
        let mut buffer = unsafe { direct_buffer(env, buffer)? };
        let data = unsafe { buffer.slice_mut(offset, length)? };
        crypto::aes_ctr_xor(data, &key, &iv).map_err(map_crypto)?;
        Ok(())
    })();
    finish_void(env, result);
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_aesCtrDecryptionByteArray(
    env: *mut JNIEnv,
    _class: jclass,
    buffer: jbyteArray,
    key: jbyteArray,
    iv: jbyteArray,
    offset: jint,
    length: jlong,
    file_offset: jint,
) {
    let result = (|| -> Result<(), JniError> {
        let key = unsafe { read_prefix::<32>(env, key, MSG_KEY)? };
        let iv = unsafe { read_prefix::<16>(env, iv, MSG_IV16)? };
        let offset = nonneg_i32(offset, MSG_OFFSET)?;
        let length = nonneg_jlong(length, MSG_LENGTH)?;
        if file_offset < 0 {
            return Err(JniError::Illegal(MSG_FILE_OFFSET));
        }
        let mut buffer = unsafe { ByteArrayElements::acquire(env, buffer, MSG_BUFFER)? };
        let end = offset
            .checked_add(length)
            .ok_or(JniError::Illegal(MSG_BUFFER_BOUNDS))?;
        if end > buffer.len() {
            return Err(JniError::Illegal(MSG_BUFFER_BOUNDS));
        }
        let data = unsafe { buffer.slice_mut(offset, length) };
        crypto::aes_ctr_xor_at_offset(data, &key, &iv, file_offset as u32)
            .map_err(map_crypto)?;
        Ok(())
    })();
    finish_void(env, result);
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_aesCbcEncryptionByteArray(
    env: *mut JNIEnv,
    _class: jclass,
    buffer: jbyteArray,
    key: jbyteArray,
    iv: jbyteArray,
    _offset: jint,
    length: jint,
    file_offset: jint,
    encrypt: jint,
) {
    let result = (|| -> Result<(), JniError> {
        let key = unsafe { read_prefix::<32>(env, key, MSG_KEY)? };
        let iv = unsafe { read_prefix::<16>(env, iv, MSG_IV16)? };
        let length = nonneg_i32(length, MSG_LENGTH)?;
        if encrypt == 0 && file_offset < 0 {
            return Err(JniError::Illegal(MSG_FILE_OFFSET));
        }
        let mut buffer = unsafe { ByteArrayElements::acquire(env, buffer, MSG_BUFFER)? };
        if length > buffer.len() {
            return Err(JniError::Illegal(MSG_BUFFER_BOUNDS));
        }
        {
            // The original JNI function ignores its `offset` parameter for byte arrays.
            let data = unsafe { buffer.slice_mut(0, length) };
            if encrypt != 0 {
                crypto::aes_cbc_encrypt(data, &key, &iv).map_err(map_crypto)?;
            } else {
                crypto::aes_cbc_decrypt_file(data, &key, &iv, file_offset as u32)
                    .map_err(map_crypto)?;
            }
        }
        Ok(())
    })();
    finish_void(env, result);
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_aesCbcEncryption(
    env: *mut JNIEnv,
    _class: jclass,
    buffer: jobject,
    key: jbyteArray,
    iv: jbyteArray,
    offset: jint,
    length: jint,
    encrypt: jint,
) {
    let result = (|| -> Result<(), JniError> {
        let key = unsafe { read_prefix::<32>(env, key, MSG_KEY)? };
        let iv = unsafe { read_prefix::<16>(env, iv, MSG_IV16)? };
        let offset = nonneg_i32(offset, MSG_OFFSET)?;
        let length = nonneg_i32(length, MSG_LENGTH)?;
        // Upstream jni.c computes `bufferBuff = GetDirectBufferAddress(...) + offset` and then
        // calls AES_cbc_encrypt(bufferBuff + offset, ...), applying the offset twice. Preserve
        // that observable behaviour for compatibility.
        let effective_offset = offset
            .checked_mul(2)
            .ok_or(JniError::Illegal(MSG_BUFFER_BOUNDS))?;
        let mut buffer = unsafe { direct_buffer(env, buffer)? };
        let data = unsafe { buffer.slice_mut(effective_offset, length)? };
        if encrypt != 0 {
            crypto::aes_cbc_encrypt(data, &key, &iv).map_err(map_crypto)?;
        } else {
            crypto::aes_cbc_decrypt(data, &key, &iv).map_err(map_crypto)?;
        }
        Ok(())
    })();
    finish_void(env, result);
}

// ---------------------------------------------------------------------------------------------
// Directory and readlink JNI entry points
// ---------------------------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_getDirSize(
    env: *mut JNIEnv,
    _class: jclass,
    path: jstring,
    doc_type: jint,
    subdirs: jboolean,
) -> jlong {
    let value = unsafe {
        with_path(env, path, |path| {
            dirs::get_dir_size(path, doc_type, subdirs != 0)
        })
        .unwrap_or(0)
    };
    finish_jlong(env, Ok(value))
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_getLastUsageFileTime(
    env: *mut JNIEnv,
    _class: jclass,
    path: jstring,
) -> jlong {
    let value = unsafe {
        with_path(env, path, |path| dirs::get_last_usage_file_time(path)).unwrap_or(0)
    };
    finish_jlong(env, Ok(value))
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_clearDir(
    env: *mut JNIEnv,
    _class: jclass,
    path: jstring,
    doc_type: jint,
    time: jlong,
    subdirs: jboolean,
) {
    let _ = unsafe {
        with_path(env, path, |path| {
            dirs::clear_dir(path, doc_type, time, subdirs != 0)
        })
    };
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_readlink(
    env: *mut JNIEnv,
    _class: jclass,
    path: jstring,
) -> jstring {
    let mut buf = [0u8; 4097];
    let result = unsafe {
        with_java_string(env, path, |chars| {
            libc::readlink(
                chars,
                buf.as_mut_ptr().cast::<c_char>(),
                4096,
            )
        })
    };
    let Some(n) = result else {
        return ptr::null_mut();
    };
    if n < 0 {
        return ptr::null_mut();
    }
    let n = n as usize;
    if n >= buf.len() {
        return ptr::null_mut();
    }
    buf[n] = 0;
    string_from_raw(env, &buf)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_org_telegram_messenger_Utilities_readlinkFd(
    env: *mut JNIEnv,
    _class: jclass,
    fd: jint,
) -> jstring {
    let mut buf = [0u8; 4097];
    let proc_path = format!("/proc/self/fd/{fd}");
    let Ok(proc_path) = CString::new(proc_path) else {
        return ptr::null_mut();
    };
    let n = unsafe {
        libc::readlink(
            proc_path.as_ptr(),
            buf.as_mut_ptr().cast::<c_char>(),
            4096,
        )
    };
    if n < 0 {
        return ptr::null_mut();
    }
    let n = n as usize;
    if n >= buf.len() {
        return ptr::null_mut();
    }
    buf[n] = 0;
    string_from_raw(env, &buf)
}
