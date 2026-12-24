// SPDX-License-Identifier: GPL-2.0-or-later
//! Directory helpers ported from `listdir`, `getDirSize`, `getLastUsageFileTime` and `clearDir` in
//! `TMessagesProj/jni/jni.c`.
//!
//! The semantics intentionally follow the C implementation, including its extension filters:
//! * entries whose names start with `.` are skipped;
//! * `doc_type` values 1..=5 select/exclude music, emoji and temporary files exactly as the C
//!   condition does (other values do not filter);
//! * scanning only counts/removes entries that are not directories according to the directory
//!   entry type; symlinks are followed by `stat` for the size/time check, but are not traversed as
//!   directories;
//! * `clear_dir` uses `atime` when it is non-zero and otherwise falls back to `mtime`, removing an
//!   entry when that timestamp is strictly less than `time`.
//!
//! One deliberate safety difference: if `stat` fails in the C `mode == 1` path the original read
//! uninitialised stack fields. Here an entry whose metadata cannot be read is left alone.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub const LISTDIR_DOCTYPE_ALL: i32 = 0;
pub const LISTDIR_DOCTYPE_OTHER_THAN_MUSIC: i32 = 1;
pub const LISTDIR_DOCTYPE_MUSIC: i32 = 2;
pub const LISTDIR_DOCTYPE2_EMOJI: i32 = 3;
pub const LISTDIR_DOCTYPE2_TEMP: i32 = 4;
pub const LISTDIR_DOCTYPE2_OTHER: i32 = 5;

#[inline]
fn ascii_ci(byte: u8, lower: u8) -> bool {
    byte.to_ascii_lowercase() == lower
}

/// Exact port of the `if (docType > 0 && len > 4)` filter expression in `jni.c`.
pub fn should_skip_for_doc_type(name: &[u8], doc_type: i32) -> bool {
    if doc_type <= 0 || name.len() <= 4 {
        return false;
    }
    let len = name.len();
    let is_music = name[len - 4] == b'.'
        && ((ascii_ci(name[len - 3], b'm')
            && ascii_ci(name[len - 2], b'p')
            && name[len - 1] == b'3')
            || (ascii_ci(name[len - 3], b'm')
                && name[len - 2] == b'4'
                && ascii_ci(name[len - 1], b'a')));
    let is_emoji = (name[len - 4] == b'.'
        && ascii_ci(name[len - 3], b't')
        && ascii_ci(name[len - 2], b'g')
        && ascii_ci(name[len - 1], b's'))
        || (len > 5
            && name[len - 5] == b'.'
            && ascii_ci(name[len - 4], b'w')
            && ascii_ci(name[len - 3], b'e')
            && ascii_ci(name[len - 2], b'b')
            && ascii_ci(name[len - 1], b'm'));
    let is_temp = (name[len - 4] == b'.'
        && ascii_ci(name[len - 3], b't')
        && ascii_ci(name[len - 2], b'm')
        && ascii_ci(name[len - 1], b'p'))
        || (len > 5
            && name[len - 5] == b'.'
            && ascii_ci(name[len - 4], b't')
            && ascii_ci(name[len - 3], b'e')
            && ascii_ci(name[len - 2], b'm')
            && ascii_ci(name[len - 1], b'p'))
        || (len > 8
            && name[len - 8] == b'.'
            && ascii_ci(name[len - 7], b'p')
            && ascii_ci(name[len - 6], b'r')
            && ascii_ci(name[len - 5], b'e')
            && ascii_ci(name[len - 4], b'l')
            && ascii_ci(name[len - 3], b'o')
            && ascii_ci(name[len - 2], b'a')
            && ascii_ci(name[len - 1], b'd'));
    (is_music && doc_type == LISTDIR_DOCTYPE_OTHER_THAN_MUSIC)
        || (!is_music && doc_type == LISTDIR_DOCTYPE_MUSIC)
        || (is_emoji && doc_type == LISTDIR_DOCTYPE2_OTHER)
        || (!is_emoji && doc_type == LISTDIR_DOCTYPE2_EMOJI)
        || (is_temp && doc_type == LISTDIR_DOCTYPE2_OTHER)
        || (!is_temp && doc_type == LISTDIR_DOCTYPE2_TEMP)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Size,
    Clean,
}

fn listdir(path: &Path, mode: Mode, doc_type: i32, time: i64, subdirs: bool) -> i64 {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => return 0,
    };
    let mut value = 0i64;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let name = entry.file_name();
        let name_bytes = name.as_bytes();
        if name_bytes.first() == Some(&b'.') {
            continue;
        }
        if should_skip_for_doc_type(name_bytes, doc_type) {
            continue;
        }
        let entry_path = entry.path();
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        if is_dir {
            if subdirs {
                value = value.wrapping_add(listdir(
                    &entry_path,
                    mode,
                    doc_type,
                    time,
                    subdirs,
                ));
            }
            continue;
        }
        match mode {
            Mode::Size => {
                if let Ok(metadata) = fs::metadata(&entry_path) {
                    value = value.wrapping_add(metadata.len() as i64);
                }
            }
            Mode::Clean => {
                // `stat` follows symlinks, like the C code. If it fails, leave the entry alone.
                if let Ok(metadata) = fs::metadata(&entry_path) {
                    let atime = metadata.atime();
                    let mtime = metadata.mtime();
                    let old = if atime != 0 {
                        atime < time
                    } else {
                        mtime < time
                    };
                    if old {
                        let _ = fs::remove_file(&entry_path);
                    }
                }
            }
        }
    }
    value
}

/// `Utilities.getDirSize(path, docType, subdirs)`.
pub fn get_dir_size(path: &Path, doc_type: i32, subdirs: bool) -> i64 {
    listdir(path, Mode::Size, doc_type, 0, subdirs)
}

/// `Utilities.getLastUsageFileTime(path)`. The original C returned uninitialised stack data when
/// `stat` failed; this returns 0 so callers treat the file as having no usable timestamp.
pub fn get_last_usage_file_time(path: &Path) -> i64 {
    match fs::metadata(path) {
        Ok(metadata) => {
            let atime = metadata.atime();
            if atime > 316_000_000 {
                atime
            } else {
                metadata.mtime()
            }
        }
        Err(_) => 0,
    }
}

/// `Utilities.clearDir(path, docType, time, subdirs)`.
pub fn clear_dir(path: &Path, doc_type: i32, time: i64, subdirs: bool) {
    let _ = listdir(path, Mode::Clean, doc_type, time, subdirs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "trutilities-test-{}-{}",
                std::process::id(),
                id
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
        fn path(&self) -> &Path {
            &self.path
        }
        fn join(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_file(path: &Path, bytes: usize) -> File {
        let mut file = File::create(path).unwrap();
        file.write_all(&vec![b'x'; bytes]).unwrap();
        file
    }

    fn set_times(path: &Path, atime: i64, mtime: i64) {
        let file = OpenOptions::new().write(true).open(path).unwrap();
        let times = fs::FileTimes::new()
            .set_accessed(UNIX_EPOCH + Duration::from_secs(atime.max(0) as u64))
            .set_modified(UNIX_EPOCH + Duration::from_secs(mtime.max(0) as u64));
        file.set_times(times).unwrap();
    }

    #[test]
    fn doc_type_filter_matches_c() {
        // Outer gate: doc_type > 0 && len > 4.
        for doc_type in 1..=5 {
            assert!(!should_skip_for_doc_type(b"x.mp3", 0));
            assert!(!should_skip_for_doc_type(b"x.mp3", -1));
            assert!(!should_skip_for_doc_type(b"abcd", doc_type));
            assert!(!should_skip_for_doc_type(b"x.mp3", 6));
        }

        // Music: .mp3 / .m4a, case-insensitive on the letters.
        for name in [&b"a.mp3"[..], b"A.MP3", b"song.Mp3", b"voice.m4a", b"VOICE.M4A"] {
            assert!(should_skip_for_doc_type(name, 1), "music excluded from non-music {name:?}");
            assert!(!should_skip_for_doc_type(name, 2), "music type keeps {name:?}");
            assert!(should_skip_for_doc_type(name, 3));
            assert!(should_skip_for_doc_type(name, 4));
            assert!(!should_skip_for_doc_type(name, 5)); // "other" keeps music
        }
        assert!(should_skip_for_doc_type(b"other.bin", 2));
        assert!(!should_skip_for_doc_type(b"other.bin", 1));

        // Emoji: .tgs / .webm.
        for name in [&b"x.tgs"[..], b"X.TGS", b"clip.webm", b"CLIP.WEBM"] {
            assert!(!should_skip_for_doc_type(name, 1));
            assert!(should_skip_for_doc_type(name, 2));
            assert!(!should_skip_for_doc_type(name, 3));
            assert!(should_skip_for_doc_type(name, 4));
            assert!(should_skip_for_doc_type(name, 5));
        }
        // Temp: .tmp / .temp / .preload.
        for name in [
            &b"x.tmp"[..],
            b"X.TMP",
            b"a.temp",
            b"A.TEMP",
            b"x.preload",
            b"X.PRELOAD",
        ] {
            assert!(!should_skip_for_doc_type(name, 1));
            assert!(should_skip_for_doc_type(name, 2));
            assert!(should_skip_for_doc_type(name, 3));
            assert!(!should_skip_for_doc_type(name, 4));
            assert!(should_skip_for_doc_type(name, 5));
        }
        // Other: only music/emoji/temp category selectors exclude it.
        assert!(!should_skip_for_doc_type(b"other.bin", 1));
        assert!(should_skip_for_doc_type(b"other.bin", 2));
        assert!(should_skip_for_doc_type(b"other.bin", 3));
        assert!(should_skip_for_doc_type(b"other.bin", 4));
        assert!(!should_skip_for_doc_type(b"other.bin", 5));
        // Ambiguous combinations: shared prefix/suffix conditions behave exactly like the C
        // precedence: isEmoji/isTemp are computed with || over suffix checks.
        assert!(should_skip_for_doc_type(b"x.tgs", 5));
        assert!(should_skip_for_doc_type(b"x.temp", 5));
        assert!(!should_skip_for_doc_type(b"x.tgsx", 5));
    }

    #[test]
    fn size_scan_filters_hidden_types_and_subdirs() {
        let tmp = TempDir::new();
        write_file(&tmp.join("song.mp3"), 10);
        write_file(&tmp.join("voice.M4A"), 20);
        write_file(&tmp.join("anim.TGS"), 30);
        write_file(&tmp.join("clip.WEBM"), 40);
        write_file(&tmp.join("x.tmp"), 50);
        write_file(&tmp.join("y.TEMP"), 60);
        write_file(&tmp.join("z.PRELOAD"), 70);
        write_file(&tmp.join("other.bin"), 80);
        write_file(&tmp.join(".hidden"), 90);
        fs::create_dir(tmp.join("sub")).unwrap();
        write_file(&tmp.join("sub/inner.mp3"), 100);
        write_file(&tmp.join("sub/inner.bin"), 200);

        assert_eq!(get_dir_size(tmp.path(), 0, false), 10 + 20 + 30 + 40 + 50 + 60 + 70 + 80);
        assert_eq!(
            get_dir_size(tmp.path(), 0, true),
            10 + 20 + 30 + 40 + 50 + 60 + 70 + 80 + 100 + 200
        );
        // other-than-music keeps emoji/temp/other but excludes music (including sub/inner.mp3).
        assert_eq!(
            get_dir_size(tmp.path(), 1, true),
            30 + 40 + 50 + 60 + 70 + 80 + 200
        );
        assert_eq!(get_dir_size(tmp.path(), 2, true), 10 + 20 + 100);
        assert_eq!(get_dir_size(tmp.path(), 3, true), 30 + 40);
        assert_eq!(get_dir_size(tmp.path(), 4, true), 50 + 60 + 70);
        assert_eq!(get_dir_size(tmp.path(), 5, true), 10 + 20 + 80 + 100 + 200);
        // Missing directory behaves like opendir failure: 0.
        assert_eq!(get_dir_size(&tmp.join("missing"), 0, true), 0);
    }

    #[test]
    fn symlinks_use_stat_target_size_but_are_not_traversed() {
        let tmp = TempDir::new();
        let target_dir = tmp.join("target");
        fs::create_dir(&target_dir).unwrap();
        write_file(&target_dir.join("inside"), 33);
        let target_file = tmp.join("target.bin");
        write_file(&target_file, 77);
        symlink(&target_file, tmp.path().join("link.bin")).unwrap();
        symlink(&target_dir, tmp.path().join("linkdir")).unwrap();

        // link.bin counts the 77-byte target. linkdir is a symlink entry, not DT_DIR: stat reports
        // the target directory's st_size, not the 33-byte file it contains; the real target/
        // directory itself is traversed and contributes 33.
        let dir_size = fs::metadata(&target_dir).unwrap().len() as i64;
        assert_eq!(get_dir_size(tmp.path(), 0, true), 33 + 77 + 77 + dir_size);
        // Missing target: stat fails, contributes 0.
        symlink(tmp.join("nowhere"), tmp.path().join("dangling")).unwrap();
        assert_eq!(get_dir_size(tmp.path(), 0, true), 33 + 77 + 77 + dir_size);
    }

    #[test]
    fn last_usage_prefers_atime_only_when_above_threshold() {
        let tmp = TempDir::new();
        let path = tmp.join("file");
        write_file(&path, 1);

        set_times(&path, 100, 1_700_000_000);
        assert_eq!(get_last_usage_file_time(&path), 1_700_000_000);

        // Exactly 316000000 is not > 316000000.
        set_times(&path, 316_000_000, 1_700_000_001);
        assert_eq!(get_last_usage_file_time(&path), 1_700_000_001);

        set_times(&path, 316_000_001, 1_700_000_002);
        assert_eq!(get_last_usage_file_time(&path), 316_000_001);

        // atime == 0 falls back to mtime.
        set_times(&path, 0, 1_700_000_003);
        assert_eq!(get_last_usage_file_time(&path), 1_700_000_003);

        // Missing path returns deterministic 0 (original read uninitialised memory).
        assert_eq!(get_last_usage_file_time(&tmp.join("missing")), 0);
    }

    #[test]
    fn clear_dir_removes_by_atime_else_mtime_and_respects_filters() {
        let tmp = TempDir::new();
        let cutoff = 1_000_000_000i64;

        // Removed: atime non-zero and old, even if mtime is new.
        write_file(&tmp.join("atime_old.mp3"), 1);
        set_times(&tmp.join("atime_old.mp3"), cutoff - 1, cutoff + 1000);
        // Kept: atime non-zero and new, even if mtime is old.
        write_file(&tmp.join("atime_new.mp3"), 1);
        set_times(&tmp.join("atime_new.mp3"), cutoff, cutoff - 1000);
        // Removed: atime == 0 and old mtime.
        write_file(&tmp.join("atime_zero_old.mp3"), 1);
        set_times(&tmp.join("atime_zero_old.mp3"), 0, cutoff - 1);
        // Kept: atime == 0 and equal mtime (strictly less required).
        write_file(&tmp.join("atime_zero_equal.mp3"), 1);
        set_times(&tmp.join("atime_zero_equal.mp3"), 0, cutoff);
        // Excluded music from non-music clear.
        write_file(&tmp.join("music.bin"), 1);
        set_times(&tmp.join("music.bin"), cutoff - 1, cutoff - 1);

        fs::create_dir(tmp.join("sub")).unwrap();
        write_file(&tmp.join("sub/deep.bin"), 1);
        set_times(&tmp.join("sub/deep.bin"), cutoff - 1, cutoff - 1);

        // docType 2 (music) with subdirs false:
        clear_dir(tmp.path(), 2, cutoff, false);
        assert!(!tmp.join("atime_old.mp3").exists());
        assert!(tmp.join("atime_new.mp3").exists());
        assert!(!tmp.join("atime_zero_old.mp3").exists());
        assert!(tmp.join("atime_zero_equal.mp3").exists());
        // music.bin isn't music, so kept; sub/deep.bin not visited.
        assert!(tmp.join("music.bin").exists());
        assert!(tmp.join("sub/deep.bin").exists());

        // Now recurse and clear non-music (docType 1), removing music.bin and sub/deep.bin.
        clear_dir(tmp.path(), 1, cutoff, true);
        assert!(!tmp.join("music.bin").exists());
        assert!(!tmp.join("sub/deep.bin").exists());
        assert!(tmp.join("sub").exists());
    }
}
