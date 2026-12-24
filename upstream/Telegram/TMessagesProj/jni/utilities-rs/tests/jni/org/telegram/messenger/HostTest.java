// SPDX-License-Identifier: GPL-2.0-or-later
package org.telegram.messenger;

import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.attribute.FileTime;
import java.util.Arrays;
import java.util.Comparator;

/**
 * Host-JVM transcript test for the twelve migrated JNI entry points.
 *
 * <p>Run with {@code -Dlib.path=/path/to/lib.so}. The program prints a deterministic transcript;
 * running it against both the Rust library and the original C implementation yields identical
 * output (except for the BoringSSL-only PBKDF2 iterations=0 quirk, checked separately with
 * {@code -Dcheck.boringssl=true}).
 */
public final class HostTest {
    private static final String KEY_HEX =
            "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
    private static final String IV16_HEX = "000102030405060708090a0b0c0d0e0f";
    private static final String IV32_HEX =
            "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    private static String hex(byte[] data) {
        StringBuilder sb = new StringBuilder(data.length * 2);
        for (byte b : data) {
            sb.append(Character.forDigit((b >>> 4) & 0xf, 16));
            sb.append(Character.forDigit(b & 0xf, 16));
        }
        return sb.toString();
    }

    private static byte[] unhex(String s) {
        byte[] out = new byte[s.length() / 2];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(s.substring(2 * i, 2 * i + 2), 16);
        }
        return out;
    }

    private static byte[] pattern(int len, int seed) {
        byte[] out = new byte[len];
        for (int i = 0; i < len; i++) {
            out[i] = (byte) ((i * 37 + seed * 11 + 5) & 0xff);
        }
        return out;
    }

    private static byte[] directToArray(ByteBuffer buffer) {
        ByteBuffer dup = buffer.duplicate();
        dup.clear();
        byte[] out = new byte[dup.remaining()];
        dup.get(out);
        return out;
    }

    private static ByteBuffer directFromArray(byte[] data) {
        ByteBuffer buffer = ByteBuffer.allocateDirect(data.length);
        buffer.put(data);
        buffer.clear();
        return buffer;
    }

    private static void line(String label, Object value) {
        System.out.println(label + "=" + value);
    }

    private static void cryptoTranscript(String keyHex, String iv16Hex, String iv32Hex) {
        byte[] key = unhex(keyHex);
        byte[] iv16 = unhex(iv16Hex);
        byte[] iv32 = unhex(iv32Hex);

        // 1. IGE direct ByteBuffer with non-zero offset: IV updates on encrypt and decrypt.
        byte[] base = pattern(80, 1);
        byte[] iv = iv32.clone();
        ByteBuffer buf = directFromArray(base);
        Utilities.aesIgeEncryption(buf, key, iv, true, 5, 48);
        byte[] afterEnc = directToArray(buf);
        line("ige_direct.enc.buffer", hex(afterEnc));
        line("ige_direct.enc.iv", hex(iv));
        ByteBuffer back = directFromArray(afterEnc);
        byte[] ivDec = iv32.clone();
        Utilities.aesIgeEncryption(back, key, ivDec, false, 5, 48);
        line("ige_direct.dec.buffer", hex(directToArray(back)));
        line("ige_direct.dec.iv", hex(ivDec));
        byte[] expected = base.clone();
        {
            byte[] payload = Arrays.copyOfRange(base, 5, 53);
            System.arraycopy(payload, 0, expected, 5, payload.length);
        }
        if (!Arrays.equals(directToArray(back), expected)) {
            throw new AssertionError("IGE direct roundtrip failed");
        }

        // 2. IGE byte[] ignores its offset argument (operates at index 0).
        byte[] arr = pattern(64, 2);
        byte[] ivArr = iv32.clone();
        Utilities.aesIgeEncryptionByteArray(arr, key, ivArr, true, 9, 48);
        line("ige_array.enc.buffer", hex(arr));
        line("ige_array.enc.iv", hex(ivArr));
        byte[] arrDec = arr.clone();
        byte[] ivArrDec = iv32.clone();
        Utilities.aesIgeEncryptionByteArray(arrDec, key, ivArrDec, false, 9, 48);
        line("ige_array.dec.buffer", hex(arrDec));
        line("ige_array.dec.iv", hex(ivArrDec));
        if (!Arrays.equals(arrDec, pattern(64, 2))) {
            throw new AssertionError("IGE byte-array roundtrip failed");
        }

        // 3. CTR direct ByteBuffer: offset honored, IV must not be written back.
        byte[] ctrBase = pattern(100, 3);
        ByteBuffer ctrBuf = directFromArray(ctrBase);
        byte[] ctrIv = unhex("00112233445566778899aabbfffffffe");
        byte[] ctrIvOriginal = ctrIv.clone();
        Utilities.aesCtrDecryption(ctrBuf, key, ctrIv, 3, 79);
        line("ctr_direct.buffer", hex(directToArray(ctrBuf)));
        line("ctr_direct.iv", hex(ctrIv));
        if (!Arrays.equals(ctrIv, ctrIvOriginal)) {
            throw new AssertionError("CTR direct modified Java IV");
        }

        // 4. CTR byte[] with offsets and file offsets.
        for (int fileOffset : new int[] {0, 1, 15, 16, 17, 31, 32, 33, 4097}) {
            byte[] ctrArr = pattern(96, 4);
            byte[] ctrArrIv = iv16.clone();
            Utilities.aesCtrDecryptionByteArray(ctrArr, key, ctrArrIv, 5, 70, fileOffset);
            line("ctr_array." + fileOffset + ".buffer", hex(ctrArr));
            line("ctr_array." + fileOffset + ".iv", hex(ctrArrIv));
            if (!Arrays.equals(ctrArrIv, iv16)) {
                throw new AssertionError("CTR byte-array modified Java IV");
            }
        }

        // 5. CBC byte[] ignores offset; encrypt then decrypt fileOffset=0.
        byte[] cbcArr = pattern(80, 5);
        byte[] cbcIv = iv16.clone();
        Utilities.aesCbcEncryptionByteArray(cbcArr, key, cbcIv, 11, 48, 999, 1);
        line("cbc_array.enc.buffer", hex(cbcArr));
        line("cbc_array.enc.iv", hex(cbcIv));
        byte[] cbcDec = cbcArr.clone();
        byte[] cbcIvDec = iv16.clone();
        Utilities.aesCbcEncryptionByteArray(cbcDec, key, cbcIvDec, 11, 48, 0, 0);
        line("cbc_array.dec.buffer", hex(cbcDec));
        line("cbc_array.dec.iv", hex(cbcIvDec));
        if (!Arrays.equals(cbcDec, pattern(80, 5))) {
            throw new AssertionError("CBC byte-array roundtrip failed");
        }
        if (!Arrays.equals(cbcIv, iv16) || !Arrays.equals(cbcIvDec, iv16)) {
            throw new AssertionError("CBC byte-array modified Java IV");
        }

        // 6. CBC byte[] decrypt with non-zero fileOffset tweaks the low 32 bits of IV.
        byte[] cbcFileBase = pattern(64, 6);
        byte[] tweakedIv = iv16.clone();
        tweakedIv[12] = 0;
        tweakedIv[13] = 0;
        tweakedIv[14] = 0;
        tweakedIv[15] = 2; // (32 + 15) / 16 == 2
        byte[] cbcFileCt = cbcFileBase.clone();
        Utilities.aesCbcEncryptionByteArray(cbcFileCt, key, tweakedIv.clone(), 0, 32, 0, 1);
        byte[] cbcFileOut = cbcFileCt.clone();
        byte[] cbcFileIv = iv16.clone();
        Utilities.aesCbcEncryptionByteArray(cbcFileOut, key, cbcFileIv, 0, 32, 32, 0);
        line("cbc_array.file32.buffer", hex(cbcFileOut));
        line("cbc_array.file32.iv", hex(cbcFileIv));
        if (!Arrays.equals(cbcFileOut, cbcFileBase)) {
            throw new AssertionError("CBC fileOffset 32 did not use tweaked IV");
        }

        // 7. CBC direct ByteBuffer preserves the original double-offset quirk.
        byte[] cbcDirectBase = pattern(100, 7);
        ByteBuffer cbcBuf = directFromArray(cbcDirectBase);
        byte[] cbcDirectIv = iv16.clone();
        Utilities.aesCbcEncryption(cbcBuf, key, cbcDirectIv, 4, 48, 1);
        line("cbc_direct.enc.buffer", hex(directToArray(cbcBuf)));
        line("cbc_direct.enc.iv", hex(cbcDirectIv));
        ByteBuffer cbcBufBack = directFromArray(directToArray(cbcBuf));
        byte[] cbcDirectIvDec = iv16.clone();
        Utilities.aesCbcEncryption(cbcBufBack, key, cbcDirectIvDec, 4, 48, 0);
        line("cbc_direct.dec.buffer", hex(directToArray(cbcBufBack)));
        line("cbc_direct.dec.iv", hex(cbcDirectIvDec));
        if (!Arrays.equals(directToArray(cbcBufBack), cbcDirectBase)) {
            throw new AssertionError("CBC direct roundtrip failed");
        }

        // 8. PBKDF2 positive iterations and lengths.
        for (int iterations : new int[] {1, 2, 3, 1000}) {
            byte[] dst = new byte[64];
            int rc = Utilities.pbkdf2("password".getBytes(), "salt".getBytes(), dst, iterations);
            line("pbkdf2." + iterations + ".rc", rc);
            line("pbkdf2." + iterations + ".dst", hex(dst));
        }
        byte[] shortDst = new byte[20];
        line("pbkdf2.short.rc", Utilities.pbkdf2("password".getBytes(), "salt".getBytes(), shortDst, 3));
        line("pbkdf2.short.dst", hex(shortDst));
        byte[] emptyPw = new byte[0];
        byte[] emptySalt = new byte[0];
        byte[] emptyDst = new byte[0];
        line("pbkdf2.empty.rc", Utilities.pbkdf2(emptyPw, emptySalt, emptyDst, 3));
        byte[] emptyOut = new byte[16];
        line("pbkdf2.empty_out.rc", Utilities.pbkdf2(emptyPw, emptySalt, emptyOut, 1));
        line("pbkdf2.empty_out.dst", hex(emptyOut));
    }

    private static void writeFile(Path path, int bytes) throws Exception {
        byte[] data = new byte[bytes];
        for (int i = 0; i < data.length; i++) {
            data[i] = (byte) ('a' + (i % 26));
        }
        Files.write(path, data);
    }

    private static void setTimes(Path path, long atime, long mtime) throws Exception {
        Files.setAttribute(path, "unix:lastAccessTime", FileTime.fromMillis(atime * 1000L));
        Files.setAttribute(path, "unix:lastModifiedTime", FileTime.fromMillis(mtime * 1000L));
    }

    private static void rmrf(Path root) throws Exception {
        if (!Files.exists(root, LinkOption.NOFOLLOW_LINKS)) {
            return;
        }
        try (var walk = Files.walk(root)) {
            walk.sorted(Comparator.reverseOrder()).forEach(p -> {
                try {
                    Files.deleteIfExists(p);
                } catch (Exception ignored) {
                }
            });
        }
    }

    private static void dirTranscript(Path root) throws Exception {
        Path scan = root.resolve("scan");
        Files.createDirectories(scan.resolve("sub"));
        writeFile(scan.resolve("song.mp3"), 10);
        writeFile(scan.resolve("voice.M4A"), 20);
        writeFile(scan.resolve("anim.TGS"), 30);
        writeFile(scan.resolve("clip.WEBM"), 40);
        writeFile(scan.resolve("x.tmp"), 50);
        writeFile(scan.resolve("y.TEMP"), 60);
        writeFile(scan.resolve("z.PRELOAD"), 70);
        writeFile(scan.resolve("other.bin"), 80);
        writeFile(scan.resolve(".hidden"), 90);
        writeFile(scan.resolve("sub/inner.mp3"), 100);
        writeFile(scan.resolve("sub/inner.bin"), 200);

        for (int docType = 0; docType <= 5; docType++) {
            for (boolean subdirs : new boolean[] {false, true}) {
                long size = Utilities.getDirSize(scan.toString(), docType, subdirs);
                line("dir.size." + docType + "." + subdirs, size);
            }
        }
        line("dir.size.missing", Utilities.getDirSize(root.resolve("missing").toString(), 0, true));

        Path file = scan.resolve("times.bin");
        writeFile(file, 1);
        for (long atime : new long[] {0, 100, 316000000L, 316000001L}) {
            setTimes(file, atime, 1700000000L);
            line("time." + atime, Utilities.getLastUsageFileTime(file.toString()));
        }
        line("time.missing", Utilities.getLastUsageFileTime(root.resolve("missing").toString()));

        Path clean = root.resolve("clean");
        Files.createDirectories(clean.resolve("sub"));
        long cutoff = 1000000000L;
        writeFile(clean.resolve("atime_old.mp3"), 1);
        setTimes(clean.resolve("atime_old.mp3"), cutoff - 1, cutoff + 1000);
        writeFile(clean.resolve("atime_new.mp3"), 1);
        setTimes(clean.resolve("atime_new.mp3"), cutoff, cutoff - 1000);
        writeFile(clean.resolve("atime_zero_old.mp3"), 1);
        setTimes(clean.resolve("atime_zero_old.mp3"), 0, cutoff - 1);
        writeFile(clean.resolve("atime_zero_equal.mp3"), 1);
        setTimes(clean.resolve("atime_zero_equal.mp3"), 0, cutoff);
        writeFile(clean.resolve("music.tgs"), 1);
        setTimes(clean.resolve("music.tgs"), cutoff - 1, cutoff - 1);
        writeFile(clean.resolve("file.bin"), 1);
        setTimes(clean.resolve("file.bin"), cutoff - 1, cutoff - 1);
        writeFile(clean.resolve("sub/deep.bin"), 1);
        setTimes(clean.resolve("sub/deep.bin"), 0, cutoff - 1);

        Utilities.clearDir(clean.toString(), 2, cutoff, false); // keep music only (mp3/m4a)
        line("clean.music_only", listing(clean));

        Utilities.clearDir(clean.toString(), 3, cutoff, true); // keep emoji (.tgs)
        line("clean.after_emoji", listing(clean));

        Utilities.clearDir(clean.toString(), 1, cutoff, true); // non-music, includes .tgs
        line("clean.after_nonmusic", listing(clean));
    }

    private static String listing(Path dir) throws Exception {
        try (var walk = Files.walk(dir)) {
            String[] names = walk.filter(p -> !p.equals(dir))
                    .map(p -> dir.relativize(p).toString())
                    .sorted()
                    .toArray(String[]::new);
            return String.join(",", names);
        }
    }

    private static void readlinkTranscript(Path root) throws Exception {
        Path target = root.resolve("target.txt");
        writeFile(target, 4);
        Path link = root.resolve("link");
        Files.createSymbolicLink(link, Paths.get("relative/target"));
        line("readlink.relative", Utilities.readlink(link.toString()));
        line("readlink.missing", String.valueOf(Utilities.readlink(root.resolve("nope").toString())));
        line("readlink.file_not_link", String.valueOf(Utilities.readlink(target.toString())));

        // The test runner redirects stdin from /dev/null, so fd 0 is a deterministic link target.
        line("readlinkFd.stdin", String.valueOf(Utilities.readlinkFd(0)));
        line("readlinkFd.invalid", String.valueOf(Utilities.readlinkFd(-1)));
        line("readlinkFd.missing", String.valueOf(Utilities.readlinkFd(999999)));
    }

    private static void boringsslQuirkCheck() {
        byte[] pw = "password".getBytes();
        byte[] salt = "salt".getBytes();
        byte[] zeroDst = new byte[64];
        int rc0 = Utilities.pbkdf2(pw, salt, zeroDst, 0);
        byte[] oneDst = new byte[64];
        int rc1 = Utilities.pbkdf2(pw, salt, oneDst, 1);
        line("boringssl.pbkdf2.iter0.rc", rc0);
        line("boringssl.pbkdf2.iter0.matches_iter1", Arrays.equals(zeroDst, oneDst));
        line("boringssl.pbkdf2.iter1.rc", rc1);
        if (rc0 != 0 || rc1 != 1 || !Arrays.equals(zeroDst, oneDst)) {
            throw new AssertionError("BoringSSL PBKDF2 iterations=0 quirk mismatch");
        }
    }

    public static void main(String[] args) throws Exception {
        String lib = System.getProperty("lib.path");
        if (lib == null) {
            throw new IllegalArgumentException("missing -Dlib.path");
        }
        System.load(lib);
        cryptoTranscript(KEY_HEX, IV16_HEX, IV32_HEX);

        Path root = Paths.get(System.getProperty("tmp.root", "/tmp/trutilities-jni-test-" + ProcessHandle.current().pid()));
        rmrf(root);
        Files.createDirectories(root);
        try {
            dirTranscript(root);
            readlinkTranscript(root);
        } finally {
            rmrf(root);
        }
        if (Boolean.getBoolean("check.boringssl")) {
            boringsslQuirkCheck();
        }
    }
}
