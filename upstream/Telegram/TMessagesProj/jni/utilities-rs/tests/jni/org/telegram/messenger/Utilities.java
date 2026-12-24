// SPDX-License-Identifier: GPL-2.0-or-later
package org.telegram.messenger;

import java.nio.ByteBuffer;

/**
 * Host-JVM test mirror of the native declarations in the real
 * {@code org.telegram.messenger.Utilities}. The class name and method descriptors are identical so
 * the JVM resolves the {@code Java_org_telegram_messenger_Utilities_*} symbols exported by the
 * native implementation under test.
 */
public final class Utilities {
    private Utilities() {}

    public static native void aesIgeEncryption(ByteBuffer buffer, byte[] key, byte[] iv, boolean encrypt, int offset, int length);
    public static native void aesIgeEncryptionByteArray(byte[] buffer, byte[] key, byte[] iv, boolean encrypt, int offset, int length);
    public static native void aesCtrDecryption(ByteBuffer buffer, byte[] key, byte[] iv, int offset, int length);
    public static native void aesCtrDecryptionByteArray(byte[] buffer, byte[] key, byte[] iv, int offset, long length, int fileOffset);
    public static native void aesCbcEncryptionByteArray(byte[] buffer, byte[] key, byte[] iv, int offset, int length, int fileOffset, int encrypt);
    public static native void aesCbcEncryption(ByteBuffer buffer, byte[] key, byte[] iv, int offset, int length, int encrypt);
    public static native String readlink(String path);
    public static native String readlinkFd(int fd);
    public static native long getDirSize(String path, int docType, boolean subdirs);
    public static native long getLastUsageFileTime(String path);
    public static native void clearDir(String path, int docType, long time, boolean subdirs);
    public static native int pbkdf2(byte[] password, byte[] salt, byte[] dst, int iterations);
}
