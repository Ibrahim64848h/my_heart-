#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Build the Rust implementation of the migrated org.telegram.messenger.Utilities JNI functions
# (AES-IGE/CTR/CBC, PBKDF2-HMAC-SHA512, directory helpers, readlink) as one prelinked static
# archive per Android ABI: prebuild/lib/<abi>/libtrutilities.a.
#
# Only the twelve Java_org_telegram_messenger_Utilities_* entry points stay global; the Rust
# standard library, allocator internals and compiler builtins are localized like libtgrust.a so
# they cannot collide with libtgrust.a or the C/C++ objects in libtmessages.
#
# Requires cargo/rustup on PATH with the Android Rust targets installed
# (rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android)
# and an Android NDK in ANDROID_NDK_HOME (or ANDROID_SDK_ROOT/ndk/$NDK_VERSION).
set -Eeuo pipefail

# The app's minSdk is 23 and current NDK r31 betas ship no API 21/22 compiler wrappers; API 23
# is accepted by every Telegram-supported device. Override with API=... if needed.
API="${API:-23}"
export API

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/common.sh"
crate_dir="$(CDPATH= cd -- "$SCRIPT_DIR/../utilities-rs" && pwd)"
jni_dir="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
cargo_toml="$crate_dir/Cargo.toml"
profile=release

if [ ! -f "$cargo_toml" ]; then
  echo "error: $cargo_toml not found" >&2
  exit 1
fi
if ! command -v cargo >/dev/null 2>&1 || ! command -v rustup >/dev/null 2>&1; then
  echo "error: cargo and rustup are needed" >&2
  exit 1
fi

# common.sh's host tag mapping is linux-aarch64, while some NDK r31 packages ship linux-arm64;
# resolve the actual prebuilt directory if the computed one does not exist.
if [ -z "${NDK_TOOLCHAIN:-}" ] || [ ! -d "$NDK_TOOLCHAIN" ]; then
  for candidate in "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*; do
    if [ -x "$candidate/bin/clang" ]; then
      NDK_TOOLCHAIN="$candidate"
      break
    fi
  done
fi
if [ -z "${NDK_TOOLCHAIN:-}" ] || [ ! -x "$NDK_TOOLCHAIN/bin/clang" ]; then
  echo "error: LLVM toolchain not found under $ANDROID_NDK_HOME/toolchains/llvm/prebuilt" >&2
  exit 1
fi

export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
RUSTC=$(rustup which rustc)
export RUSTC
toolchain=$(rustup show active-toolchain | cut -d' ' -f1)

rust_target_of() {
  case "$1" in
    arm64-v8a) echo aarch64-linux-android ;;
    armeabi-v7a) echo armv7-linux-androideabi ;;
    x86) echo i686-linux-android ;;
    x86_64) echo x86_64-linux-android ;;
    *) echo "error: unsupported ABI: $1" >&2; return 1 ;;
  esac
}

missing_targets=
installed_targets=$(rustup target list --toolchain "$toolchain" --installed)
for abi in $ABIS; do
  target=$(rust_target_of "$abi")
  if ! printf '%s\n' "$installed_targets" | grep -qx "$target"; then
    missing_targets="$missing_targets $target"
  fi
done
if [ -n "$missing_targets" ]; then
  echo "error: Rust Android targets are not installed:$missing_targets" >&2
  echo "install them with: rustup target add --toolchain $toolchain$missing_targets" >&2
  exit 1
fi

target_dir=${CARGO_TARGET_DIR:-"$crate_dir/target"}
mkdir -p "$target_dir"
target_dir=$(CDPATH= cd -- "$target_dir" && pwd)
export CARGO_TARGET_DIR="$target_dir"
unset CARGO_INCREMENTAL RUSTFLAGS
CARGO_INCREMENTAL=0
export CARGO_INCREMENTAL

objcopy="$NDK_TOOLCHAIN/bin/llvm-objcopy"
lld="$NDK_TOOLCHAIN/bin/ld.lld"
ar="$NDK_TOOLCHAIN/bin/llvm-ar"
for tool in "$objcopy" "$lld" "$ar"; do
  if [ ! -x "$tool" ]; then
    echo "error: $(basename "$tool") not found at $tool (set ANDROID_NDK_HOME)" >&2
    exit 1
  fi
done

rust_sysroot=$("$RUSTC" --print sysroot)
rust_cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1}"
export TZ=UTC
export LC_ALL=C

echo "Building Rust Utilities JNI archive"
echo "  rustc:      $("$RUSTC" --version)"
echo "  profile:    $profile"
echo "  API:        $API"
echo "  ABIs:       $ABIS"
echo "  target dir: $target_dir"

temporary_archive=
cleanup() {
  if [ -n "$temporary_archive" ] && [ -f "$temporary_archive" ]; then
    unlink "$temporary_archive"
  fi
}
trap cleanup EXIT HUP INT TERM

for abi in $ABIS; do
  rust_target=$(rust_target_of "$abi")
  destination="$(abi_output_dir "$abi")/libtrutilities.a"

  CARGO_ENCODED_RUSTFLAGS=
  append_rustflag() {
    if [ -n "$CARGO_ENCODED_RUSTFLAGS" ]; then
      CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS$(printf '\037')"
    fi
    CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS$1"
  }
  append_rustflag "--remap-path-prefix=$crate_dir=/jni/utilities-rs"
  append_rustflag "--remap-path-prefix=$jni_dir=/jni"
  append_rustflag "--remap-path-prefix=$target_dir=/utilities-rust-target"
  append_rustflag "--remap-path-prefix=$rust_sysroot=/rust-sysroot"
  append_rustflag "--remap-path-prefix=$rust_cargo_home=/cargo-home"
  append_rustflag "-Cdebuginfo=0"
  if [ "$abi" = arm64-v8a ]; then
    # aes 0.8.4 uses ARMv8 Crypto Extensions with runtime HWCAP detection when this cfg is set.
    append_rustflag "--cfg"
    append_rustflag "aes_armv8"
  fi
  export CARGO_ENCODED_RUSTFLAGS

  case "$abi" in
    armeabi-v7a) clang_triple=armv7a-linux-androideabi ;;
    *) clang_triple=$rust_target ;;
  esac
  clang="$NDK_TOOLCHAIN/bin/${clang_triple}${API}-clang"
  if [ ! -x "$clang" ]; then
    echo "error: NDK compiler $clang not found" >&2
    exit 1
  fi
  target_env=$(printf '%s' "$rust_target" | tr '-' '_')
  target_key=$(printf '%s' "$rust_target" | tr '[:lower:]-' '[:upper:]_')
  export "CC_$target_env=$clang"
  export "CXX_$target_env=${clang}++"
  export "AR_$target_env=$ar"
  export "CARGO_TARGET_${target_key}_LINKER=$clang"

  echo "Building $abi ($rust_target)"
  (cd "$crate_dir" && cargo build --lib --locked --offline --profile "$profile" --target "$rust_target")

  artifact="$target_dir/$rust_target/$profile/libtrutilities.a"
  if [ ! -f "$artifact" ]; then
    echo "error: Cargo did not emit $artifact" >&2
    exit 1
  fi

  prelinked="$target_dir/$rust_target/$profile/trutilities.o"
  "$lld" -r --whole-archive "$artifact" -o "$prelinked"
  "$objcopy" --wildcard \
    --keep-global-symbol='Java_org_telegram_messenger_Utilities_*' \
    "$prelinked"

  mkdir -p "$(dirname "$destination")"
  temporary_archive=$(mktemp "$(dirname "$destination")/.libtrutilities.a.XXXXXX")
  unlink "$temporary_archive"
  "$ar" rcD "$temporary_archive" "$prelinked"
  chmod 0644 "$temporary_archive"
  mv -f "$temporary_archive" "$destination"
  temporary_archive=
  finalize_archive "$destination"

  bytes=$(wc -c < "$destination" | tr -d ' ')
  echo "Wrote $destination ($bytes bytes)"
done

# Record provenance next to the other prebuilt metadata.
record="$INCLUDE_DIR/UTILITIES_RUST_COMMITS"
mkdir -p "$INCLUDE_DIR"
touch "$record"
crate_commit=$(git -C "$jni_dir" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)
if [ -n "$(git -C "$jni_dir" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
  crate_commit="$crate_commit-dirty"
fi
sources="rustc=$("$RUSTC" --version | cut -d' ' -f2) telegram=$crate_commit crate=utilities-rs"
for abi in $ABIS; do
  { grep -v "^$abi " "$record" || true; printf '%s %s\n' "$abi" "$sources"; } | sort > "$record.tmp"
  mv -f "$record.tmp" "$record"
done
chmod 0644 "$record"
echo "Wrote $record"

echo "Rust Utilities JNI archives are ready."
