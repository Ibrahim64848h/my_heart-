#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Host-JVM differential test for the Rust Utilities JNI replacement.
#
# Builds:
#   * Rust cdylib from TMessagesProj/jni/utilities-rs
#   * Reference cdylib from the original C wrappers (test oracle only, host OpenSSL 3)
#   * Java transcript test class
# Then runs the same transcript against both libraries and diffs the output byte-for-byte.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CRATE="$HERE/../.."
ROOT="$(cd "$CRATE/../../../../.." && pwd)" # workspace root /home/ubuntu/telegram-rust
source "$ROOT/toolchain/env.sh"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"

BUILD="$CRATE/tests/jni/build"
rm -rf "$BUILD"
mkdir -p "$BUILD/classes"

echo "== building Rust cdylib =="
(cd "$CRATE" && cargo build --offline)
RUST_SO="$CRATE/target/debug/libtrutilities.so"

echo "== building Java test =="
javac -d "$BUILD/classes" \
    "$HERE/org/telegram/messenger/Utilities.java" \
    "$HERE/org/telegram/messenger/HostTest.java"

echo "== building C reference cdylib =="
cc -shared -fPIC -O2 \
    -I"$JAVA_HOME/include" -I"$JAVA_HOME/include/linux" -I/usr/include/node \
    "$HERE/ref/ref_utilities.c" \
    -Wl,-rpath,/lib/aarch64-linux-gnu /lib/aarch64-linux-gnu/libcrypto.so.3 \
    -o "$BUILD/librefutilities.so"

run_one() {
    local name="$1" lib="$2" out="$3" extra="${4:-}"
    echo "== running $name =="
    java -Dlib.path="$lib" -Dtmp.root="$BUILD/tmp-$name" $extra \
        -cp "$BUILD/classes" org.telegram.messenger.HostTest \
        < /dev/null > "$out"
}

run_one rust "$RUST_SO" "$BUILD/rust.txt" "-Dcheck.boringssl=true"
run_one ref "$BUILD/librefutilities.so" "$BUILD/ref.txt"

echo "== diffing transcripts =="
# The Rust run additionally asserts BoringSSL-pinned PBKDF2 quirks that the host OpenSSL 3
# reference library does not have; those lines are checked separately and excluded from the diff.
grep -v '^boringssl\.' "$BUILD/rust.txt" > "$BUILD/rust-common.txt"
diff -u "$BUILD/ref.txt" "$BUILD/rust-common.txt"
grep -qx 'boringssl.pbkdf2.iter0.rc=0' "$BUILD/rust.txt"
grep -qx 'boringssl.pbkdf2.iter0.matches_iter1=true' "$BUILD/rust.txt"
grep -qx 'boringssl.pbkdf2.iter1.rc=1' "$BUILD/rust.txt"
echo "JNI differential test passed ($(wc -l < "$BUILD/ref.txt") common transcript lines + 3 BoringSSL-specific assertions)"
