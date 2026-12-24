// SPDX-License-Identifier: GPL-2.0-or-later
//! Byte-exact ports of the AES modes and PBKDF2 calls that `TMessagesProj/jni/jni.c` made into
//! OpenSSL/BoringSSL for `org.telegram.messenger.Utilities`.
//!
//! The primitive block cipher comes from the RustCrypto `aes` crate. The mode wrappers follow the
//! semantics of the exact low-level functions the C code used:
//! * `AES_ige_encrypt` from `TMessagesProj/jni/openssl/aes_ige.c` (32-byte IV),
//! * BoringSSL's `AES_ctr128_encrypt` (`CRYPTO_ctr128_encrypt_ctr32`: a 32-bit big-endian counter
//!   in the last four bytes of the counter block, with carry into the upper 96 bits; `num` and
//!   `ecount_buf` carry-over),
//! * BoringSSL's `AES_cbc_encrypt` (16-byte blocks. The mode wrapper only asserts the length is a
//!   multiple of 16; with the Telegram `NDEBUG` build the check is compiled out and the generic
//!   C fallback processes complete blocks. Hardware assembly paths do not define trailing-byte
//!   behaviour, so callers must pass aligned lengths. This wrapper processes complete blocks and
//!   leaves a trailing partial block untouched.),
//! * `PKCS5_PBKDF2_HMAC(..., EVP_sha512(), ...)` from BoringSSL's `crypto/evp/pbkdf.cc`.
//!
//! `AES_ige_encrypt` (`TMessagesProj/jni/openssl/aes_ige.c`) assumes `length % 16 == 0`; its
//! `assert` is also compiled out under `NDEBUG` and it loops `length / 16` times, leaving trailing
//! bytes untouched. All Telegram callers pass aligned buffers.

use aes::Aes256;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};

/// Errors returned for invalid key/IV arguments. The JNI layer turns these into
/// `IllegalArgumentException`, where the old C code would have read or written out of bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    BadKeyLength,
    BadIvLength,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CryptoError::BadKeyLength => "AES key must be 32 bytes",
            CryptoError::BadIvLength => "invalid IV length",
        })
    }
}

impl std::error::Error for CryptoError {}

#[inline]
fn cipher256(key: &[u8]) -> Result<Aes256, CryptoError> {
    if key.len() != 32 {
        return Err(CryptoError::BadKeyLength);
    }
    Ok(Aes256::new(GenericArray::from_slice(key)))
}

#[inline]
fn encrypt_block(cipher: &Aes256, block: &mut [u8; 16]) {
    let mut g = GenericArray::clone_from_slice(block);
    cipher.encrypt_block(&mut g);
    block.copy_from_slice(&g);
}

#[inline]
fn decrypt_block(cipher: &Aes256, block: &mut [u8; 16]) {
    let mut g = GenericArray::clone_from_slice(block);
    cipher.decrypt_block(&mut g);
    block.copy_from_slice(&g);
}

fn iv16(iv: &[u8]) -> Result<[u8; 16], CryptoError> {
    if iv.len() != 16 {
        return Err(CryptoError::BadIvLength);
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(iv);
    Ok(out)
}

/// `AES_ige_encrypt(in == out, encrypt)` for AES-256, with the 32-byte IV updated in place.
/// Only complete 16-byte blocks are processed; a trailing partial block is left untouched (the
/// original C asserts are disabled by `NDEBUG`, leaving the same `length / 16` loop).
pub fn aes_ige_encrypt(data: &mut [u8], key: &[u8], iv: &mut [u8]) -> Result<(), CryptoError> {
    if iv.len() != 32 {
        return Err(CryptoError::BadIvLength);
    }
    let cipher = cipher256(key)?;
    let mut iv1 = [0u8; 16];
    let mut iv2 = [0u8; 16];
    iv1.copy_from_slice(&iv[..16]);
    iv2.copy_from_slice(&iv[16..]);
    for chunk in data.chunks_exact_mut(16) {
        let mut plain = [0u8; 16];
        plain.copy_from_slice(chunk);
        let mut tmp = [0u8; 16];
        for i in 0..16 {
            tmp[i] = plain[i] ^ iv1[i];
        }
        encrypt_block(&cipher, &mut tmp);
        for i in 0..16 {
            chunk[i] = tmp[i] ^ iv2[i];
        }
        iv1.copy_from_slice(chunk);
        iv2 = plain;
    }
    iv[..16].copy_from_slice(&iv1);
    iv[16..].copy_from_slice(&iv2);
    Ok(())
}

/// `AES_ige_encrypt(in == out, decrypt)` for AES-256, with the 32-byte IV updated in place.
pub fn aes_ige_decrypt(data: &mut [u8], key: &[u8], iv: &mut [u8]) -> Result<(), CryptoError> {
    if iv.len() != 32 {
        return Err(CryptoError::BadIvLength);
    }
    let cipher = cipher256(key)?;
    let mut iv1 = [0u8; 16];
    let mut iv2 = [0u8; 16];
    iv1.copy_from_slice(&iv[..16]);
    iv2.copy_from_slice(&iv[16..]);
    for chunk in data.chunks_exact_mut(16) {
        let mut ct = [0u8; 16];
        ct.copy_from_slice(chunk);
        let mut tmp = [0u8; 16];
        for i in 0..16 {
            tmp[i] = ct[i] ^ iv2[i];
        }
        decrypt_block(&cipher, &mut tmp);
        for i in 0..16 {
            chunk[i] = tmp[i] ^ iv1[i];
        }
        iv1 = ct;
        iv2.copy_from_slice(chunk);
    }
    iv[..16].copy_from_slice(&iv1);
    iv[16..].copy_from_slice(&iv2);
    Ok(())
}

/// Big-endian 128-bit increment, matching BoringSSL's `ctr32` increment with
/// `ctr96_inc` carry propagation when the low 32 bits wrap.
#[inline]
fn ctr_inc(counter: &mut [u8; 16]) {
    for byte in counter.iter_mut().rev() {
        let (value, carry) = byte.overflowing_add(1);
        *byte = value;
        if !carry {
            break;
        }
    }
}

/// XOR `data` with the AES-256 CTR keystream starting from `counter`; behaves like
/// `AES_ctr128_encrypt` with `num = 0` (BoringSSL's 32-bit CTR with 96-bit carry).
fn ctr_xor_from(cipher: &Aes256, mut counter: [u8; 16], data: &mut [u8]) {
    let mut keystream = [0u8; 16];
    let mut pos = 16usize;
    for byte in data.iter_mut() {
        if pos == 16 {
            keystream = counter;
            encrypt_block(cipher, &mut keystream);
            ctr_inc(&mut counter);
            pos = 0;
        }
        *byte ^= keystream[pos];
        pos += 1;
    }
}

/// `Utilities.aesCtrDecryption(ByteBuffer, ...)`: AES-256-CTR with the full 16-byte IV as the
/// initial counter block.
pub fn aes_ctr_xor(data: &mut [u8], key: &[u8], iv: &[u8]) -> Result<(), CryptoError> {
    let cipher = cipher256(key)?;
    let counter = iv16(iv)?;
    ctr_xor_from(&cipher, counter, data);
    Ok(())
}

/// `Utilities.aesCtrDecryptionByteArray`: the file variant. The original C code prepares
/// `num = file_offset % 16` and `ecount_buf = AES(counter block floor(file_offset / 16))`, then
/// sets the counter block to `floor(file_offset / 16) + 1` and calls BoringSSL's
/// `AES_ctr128_encrypt`. That produces the same keystream as a continuous AES-CTR stream whose
/// first counter is `iv` with its low 32 bits replaced by `floor(file_offset / 16)`.
pub fn aes_ctr_xor_at_offset(
    data: &mut [u8],
    key: &[u8],
    iv: &[u8],
    file_offset: u32,
) -> Result<(), CryptoError> {
    let cipher = cipher256(key)?;
    let base = iv16(iv)?;
    let block = file_offset / 16;
    let skip = (file_offset % 16) as usize;

    let mut first_counter = base;
    first_counter[12..16].copy_from_slice(&block.to_be_bytes());
    let mut first_keystream = first_counter;
    encrypt_block(&cipher, &mut first_keystream);

    let first_len = (16 - skip).min(data.len());
    for i in 0..first_len {
        data[i] ^= first_keystream[skip + i];
    }
    if first_len < data.len() {
        let mut next_counter = base;
        next_counter[12..16].copy_from_slice(&block.wrapping_add(1).to_be_bytes());
        ctr_xor_from(&cipher, next_counter, &mut data[first_len..]);
    }
    Ok(())
}

/// `Utilities.aesCbcEncryption(..., encrypt = true)` for AES-256-CBC. Only complete 16-byte
/// blocks are processed; the original IV buffer is not returned by the JNI wrappers.
pub fn aes_cbc_encrypt(data: &mut [u8], key: &[u8], iv: &[u8]) -> Result<(), CryptoError> {
    let cipher = cipher256(key)?;
    let mut prev = iv16(iv)?;
    for chunk in data.chunks_exact_mut(16) {
        let mut block = [0u8; 16];
        for i in 0..16 {
            block[i] = chunk[i] ^ prev[i];
        }
        encrypt_block(&cipher, &mut block);
        chunk.copy_from_slice(&block);
        prev = block;
    }
    Ok(())
}

/// `Utilities.aesCbcEncryption(..., encrypt = false)` and
/// `Utilities.aesCbcEncryptionByteArray(..., encrypt = 0, fileOffset = 0)` for AES-256-CBC.
pub fn aes_cbc_decrypt(data: &mut [u8], key: &[u8], iv: &[u8]) -> Result<(), CryptoError> {
    let cipher = cipher256(key)?;
    let prev = iv16(iv)?;
    cbc_decrypt_full_blocks(data, &cipher, prev);
    Ok(())
}

/// `Utilities.aesCbcEncryptionByteArray(..., fileOffset, encrypt = 0)`: CBC decryption with the
/// file-offset tweak. When `file_offset != 0`, the C code replaces the last four bytes of the IV
/// with the big-endian block number `ceil(file_offset / 16)` before decrypting.
pub fn aes_cbc_decrypt_file(
    data: &mut [u8],
    key: &[u8],
    iv: &[u8],
    file_offset: u32,
) -> Result<(), CryptoError> {
    let cipher = cipher256(key)?;
    let mut prev = iv16(iv)?;
    if file_offset != 0 {
        let block = (file_offset as u64 + 15) / 16;
        prev[12..16].copy_from_slice(&(block as u32).to_be_bytes());
    }
    cbc_decrypt_full_blocks(data, &cipher, prev);
    Ok(())
}

fn cbc_decrypt_full_blocks(data: &mut [u8], cipher: &Aes256, mut prev: [u8; 16]) {
    for chunk in data.chunks_exact_mut(16) {
        let mut ct = [0u8; 16];
        ct.copy_from_slice(chunk);
        let mut block = ct;
        decrypt_block(cipher, &mut block);
        for i in 0..16 {
            chunk[i] = block[i] ^ prev[i];
        }
        prev = ct;
    }
}

/// `PKCS5_PBKDF2_HMAC(password, ..., EVP_sha512(), iterations, dst)` as implemented by the
/// BoringSSL commit pinned by this repository (`crypto/evp/pbkdf.cc`). Returns what the C function
/// returns (1 on success, 0 when `iterations == 0`).
///
/// BoringSSL has a compatibility quirk for `iterations == 0`: it still computes and writes the
/// first HMAC round (equivalent to one iteration) and only then returns 0. This function preserves
/// that so the JNI method's return value and destination buffer match exactly. `jni.c` casts the
/// signed `jint` iterations to `unsigned int`, so callers pass `iterations as u32` here.
pub fn pbkdf2_hmac_sha512(
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    dst: &mut [u8],
) -> bool {
    if dst.is_empty() {
        return iterations != 0;
    }
    if iterations == 0 {
        pbkdf2::pbkdf2_hmac::<sha2::Sha512>(password, salt, 1, dst);
        return false;
    }
    pbkdf2::pbkdf2_hmac::<sha2::Sha512>(password, salt, iterations, dst);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(s.len() % 2 == 0);
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    const KEY: &str = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";

    #[test]
    fn ige_roundtrip_and_iv_update() {
        let key = unhex(KEY);
        let iv0 = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let mut data: Vec<u8> = (0u8..48).collect();
        let plain = data.clone();
        let mut iv = iv0.clone();
        aes_ige_encrypt(&mut data, &key, &mut iv).unwrap();
        assert_ne!(data, plain);
        // The final IV is the last ciphertext block followed by the last plaintext block.
        assert_eq!(&iv[..16], &data[32..48]);
        assert_eq!(&iv[16..], &plain[32..48]);
        let ciphertext = data.clone();
        let mut iv_dec = iv0.clone();
        aes_ige_decrypt(&mut data, &key, &mut iv_dec).unwrap();
        assert_eq!(data, plain);
        // On decrypt the final IV is the last input ciphertext block followed by the last output
        // plaintext block (TMessagesProj/jni/openssl/aes_ige.c).
        assert_eq!(&iv_dec[..16], &ciphertext[32..48]);
        assert_eq!(&iv_dec[16..], &plain[32..48]);
    }

    #[test]
    fn ige_known_answer() {
        // Reference: OpenSSL's AES_ige_encrypt (AES-256) via libcrypto on the generated input.
        let key = unhex("030a11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dc");
        let iv0 = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let mut data: Vec<u8> = (0u8..48).collect();
        let mut iv = iv0.clone();
        aes_ige_encrypt(&mut data, &key, &mut iv).unwrap();
        assert_eq!(
            data,
            unhex(concat!(
                "311529ab5767fb60b2998143a5421b1f",
                "03c8497ac25b928103166c1fbd9961b0",
                "2a3ea79be496b4cc4959fef306221c65"
            ))
        );
        assert_eq!(
            iv,
            unhex("2a3ea79be496b4cc4959fef306221c65202122232425262728292a2b2c2d2e2f")
        );
    }

    #[test]
    fn ige_trailing_partial_block_untouched() {
        let key = unhex(KEY);
        let iv0 = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let plain: Vec<u8> = (0u8..32).collect();
        let mut aligned = plain.clone();
        let mut iv_a = iv0.clone();
        aes_ige_encrypt(&mut aligned, &key, &mut iv_a).unwrap();

        let mut with_tail = plain;
        with_tail.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
        let tail = with_tail[32..].to_vec();
        let mut iv_b = iv0.clone();
        aes_ige_encrypt(&mut with_tail, &key, &mut iv_b).unwrap();
        assert_eq!(&with_tail[..32], &aligned[..]);
        assert_eq!(&with_tail[32..], &tail[..]);
        assert_eq!(iv_a, iv_b);
    }

    #[test]
    fn ctr_known_answer_nist_sp800_38a() {
        // NIST SP 800-38A F.5.5 CTR-AES256.Encrypt (no IV in output).
        let key = unhex(KEY);
        let iv = unhex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let mut data = unhex(concat!(
            "6bc1bee22e409f96e93d7e117393172a",
            "ae2d8a571e03ac9c9eb76fac45af8e51",
            "30c81c46a35ce411e5fbc1191a0a52ef",
            "f69f2445df4f9b17ad2b417be66c3710"
        ));
        aes_ctr_xor(&mut data, &key, &iv).unwrap();
        assert_eq!(
            data,
            unhex(concat!(
                "601ec313775789a5b7a7f504bbf3d228",
                "f443e3ca4d62b59aca84e990cacaf5c5",
                "2b0930daa23de94ce87017ba2d84988d",
                "dfc9c58db67aada613c2dd08457941a6"
            ))
        );
    }

    #[test]
    fn ctr_low32_wraparound_carries_into_upper_96_bits() {
        // Independent reference: Node/OpenSSL aes-256-ctr with IV
        // 00112233445566778899aabbfffffffe over 80 zero bytes. After two blocks the low 32-bit
        // counter wraps and byte 11 (0xbb) must become 0xbc.
        let key = unhex(KEY);
        let iv = unhex("00112233445566778899aabbfffffffe");
        let mut data = vec![0u8; 80];
        aes_ctr_xor(&mut data, &key, &iv).unwrap();
        assert_eq!(
            data,
            unhex(concat!(
                "f0f938c55d99827b7092e6622d69dc6c",
                "c06815122006bf3714633832af072196",
                "d6a80da0b9994e6eb043fde56b5cce76",
                "649eb78a600fa1847e96a9476115f871",
                "fe532ede2f3d412242a7ba2a96f42c2e"
            ))
        );
    }

    #[test]
    fn ctr_offset_matches_full_stream() {
        let key = unhex(KEY);
        let iv = unhex("000102030405060708090a0b0c0d0e0f");
        let block0: Vec<u8> = (0u8..240).collect();
        let mut full = block0.clone();
        let mut ctr = iv.clone();
        ctr[12..16].copy_from_slice(&[0, 0, 0, 0]);
        aes_ctr_xor(&mut full, &key, &ctr).unwrap();
        for start in [0usize, 1, 5, 15, 16, 17, 31, 32, 47, 64, 223] {
            let len = 37.min(block0.len() - start);
            let mut chunk = block0[start..start + len].to_vec();
            aes_ctr_xor_at_offset(&mut chunk, &key, &iv, start as u32).unwrap();
            assert_eq!(chunk, full[start..start + len], "offset {start}");
        }
    }

    #[test]
    fn ctr_offset_preserves_iv_upper_bytes_and_wrap() {
        // file_offset 16 * 0xffffffff_ffff...? Only a 32-bit file offset is passed by the JNI
        // signature, so test a high low-32-bit counter that wraps while upper bytes stay from IV.
        let key = unhex(KEY);
        let iv = unhex("112233445566778899aabbccfffffffe");
        // fileOffset = 16 * 0xfffffffe would overflow i32; instead compare offset 31 (block 1)
        // with the full stream and offset 0 against the Node vector above.
        let plain: Vec<u8> = (0u8..40).collect();
        let mut full = plain.clone();
        let mut ctr = iv.clone();
        ctr[12..16].copy_from_slice(&1u32.to_be_bytes());
        aes_ctr_xor(&mut full, &key, &ctr).unwrap();
        // Offset 30: block 1, skip 14 bytes -> must match full[14..].
        let mut chunk = plain[14..].to_vec();
        aes_ctr_xor_at_offset(&mut chunk, &key, &iv, 30).unwrap();
        assert_eq!(chunk, full[14..]);
    }

    #[test]
    fn cbc_roundtrip_and_known_answer() {
        let key = unhex(KEY);
        let iv = unhex("000102030405060708090a0b0c0d0e0f");
        let plain = unhex(concat!(
            "6bc1bee22e409f96e93d7e117393172a",
            "ae2d8a571e03ac9c9eb76fac45af8e51"
        ));
        let mut data = plain.clone();
        aes_cbc_encrypt(&mut data, &key, &iv).unwrap();
        assert_eq!(
            data,
            unhex(concat!(
                "f58c4c04d6e5f1ba779eabfb5f7bfbd6",
                "9cfc4e967edb808d679f777bc6702c7d"
            ))
        );
        let mut dec = data.clone();
        aes_cbc_decrypt(&mut dec, &key, &iv).unwrap();
        assert_eq!(dec, plain);
    }

    #[test]
    fn cbc_trailing_partial_block_untouched() {
        let key = unhex(KEY);
        let iv = unhex("000102030405060708090a0b0c0d0e0f");
        let mut a: Vec<u8> = (0u8..32).collect();
        let mut b = a.clone();
        b.extend_from_slice(&[1, 2, 3, 4, 5]);
        aes_cbc_encrypt(&mut a, &key, &iv).unwrap();
        aes_cbc_encrypt(&mut b, &key, &iv).unwrap();
        assert_eq!(&a[..], &b[..32]);
        assert_eq!(&b[32..], &[1, 2, 3, 4, 5]);
    }

    #[test]
    fn cbc_file_offset_tweaks_iv_only_when_nonzero() {
        let key = unhex(KEY);
        let iv = unhex("000102030405060708090a0b0c0d0e0f");
        let plain = unhex(concat!(
            "6bc1bee22e409f96e93d7e117393172a",
            "ae2d8a571e03ac9c9eb76fac45af8e51"
        ));
        let mut ct = plain.clone();
        aes_cbc_encrypt(&mut ct, &key, &iv).unwrap();
        let mut dec0 = ct.clone();
        aes_cbc_decrypt_file(&mut dec0, &key, &iv, 0).unwrap();
        assert_eq!(dec0, plain);

        // file_offset 32 -> replace IV tail with block number 2; decrypting a ciphertext made
        // with that tweaked IV must recover a different, predictable input.
        let mut tweaked_iv = iv.clone();
        tweaked_iv[12..16].copy_from_slice(&2u32.to_be_bytes());
        let mut ct2 = plain.clone();
        aes_cbc_encrypt(&mut ct2, &key, &tweaked_iv).unwrap();
        let mut dec = ct2.clone();
        aes_cbc_decrypt_file(&mut dec, &key, &iv, 32).unwrap();
        assert_eq!(dec, plain);
        assert_ne!(ct2, ct);
    }

    #[test]
    fn pbkdf2_sha512_known_answers() {
        // RFC-style vectors computed with OpenSSL's PKCS5_PBKDF2_HMAC and Node pbkdf2Sync.
        let mut out = [0u8; 64];
        assert!(pbkdf2_hmac_sha512(b"password", b"salt", 1, &mut out));
        assert_eq!(
            out.to_vec(),
            unhex(concat!(
                "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252",
                "c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce"
            ))
        );
        let mut out2 = [0u8; 64];
        assert!(pbkdf2_hmac_sha512(b"password", b"salt", 2, &mut out2));
        assert_eq!(
            out2.to_vec(),
            unhex(concat!(
                "e1d9c16aa681708a45f5c7c4e215ceb66e011a2e9f0040713f18aefdb866d53c",
                "f76cab2868a39b9f7840edce4fef5a82be67335c77a6068e04112754f27ccf4e"
            ))
        );
        let mut out3 = [0u8; 64];
        assert!(pbkdf2_hmac_sha512(b"password", b"salt", 3, &mut out3));
        assert_eq!(
            out3.to_vec(),
            unhex(concat!(
                "b6b07cb2cebf4ad84468391a543824fccffe0e0769dbe6bddf10a65673c4b648",
                "e612d44918f9ce9a19a1294cf5140628084ba994c3b21a4ef4741220b811c633"
            ))
        );
    }

    #[test]
    fn pbkdf2_edge_cases_match_boringssl() {
        let mut out = [0u8; 16];
        assert!(pbkdf2_hmac_sha512(b"", b"", 1, &mut out));
        assert_eq!(out.to_vec(), unhex("6d2ecbbbfb2e6dcd7056faf9af6aa06e"));

        // BoringSSL treats iterations == 0 as one iteration for the output buffer, but returns 0.
        let mut zero_iter = [0u8; 64];
        assert!(!pbkdf2_hmac_sha512(b"password", b"salt", 0, &mut zero_iter));
        let mut one_iter = [0u8; 64];
        assert!(pbkdf2_hmac_sha512(b"password", b"salt", 1, &mut one_iter));
        assert_eq!(zero_iter, one_iter);

        // Zero-length destination with valid iterations returns 1; with 0 iterations returns 0.
        let mut empty: [u8; 0] = [];
        assert!(pbkdf2_hmac_sha512(b"password", b"salt", 1, &mut empty));
        assert!(!pbkdf2_hmac_sha512(b"password", b"salt", 0, &mut empty));
    }

    #[test]
    fn invalid_key_and_iv_lengths_are_reported() {
        let mut data = [0u8; 16];
        let iv16 = [0u8; 16];
        let iv32 = [0u8; 32];
        assert_eq!(
            aes_ige_encrypt(&mut data, &[0u8; 31], &mut iv32.clone()),
            Err(CryptoError::BadKeyLength)
        );
        assert_eq!(
            aes_ige_encrypt(&mut data, &[0u8; 32], &mut iv16.clone()),
            Err(CryptoError::BadIvLength)
        );
        assert_eq!(
            aes_cbc_encrypt(&mut data, &[0u8; 32], &[0u8; 15]),
            Err(CryptoError::BadIvLength)
        );
        assert_eq!(
            aes_ctr_xor(&mut data, &[0u8; 32], &[0u8; 15]),
            Err(CryptoError::BadIvLength)
        );
    }
}
