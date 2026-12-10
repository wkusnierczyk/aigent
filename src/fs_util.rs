//! Symlink-safe filesystem helpers.
//!
//! These helpers use `symlink_metadata()` instead of `metadata()` to avoid
//! following symlinks. This prevents symlink-based directory escape attacks
//! in security-sensitive paths like skill directory traversal.

use std::fs::OpenOptions;
use std::io::{Read, Seek, Write};
use std::path::Path;

use crate::errors::{AigentError, Result};
use crate::parser::MAX_FILE_SIZE;

/// Returns `true` if the path is a regular file (not a symlink).
///
/// Uses `symlink_metadata()` to avoid following symlinks.
#[must_use]
pub fn is_regular_file(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

/// Returns `true` if the path is a regular directory (not a symlink).
///
/// Uses `symlink_metadata()` to avoid following symlinks.
#[must_use]
pub(crate) fn is_regular_dir(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_dir())
        .unwrap_or(false)
}

/// Returns `true` if the path is a symlink.
#[must_use]
pub(crate) fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Reads a regular file of at most 1 MiB, without following a symlink.
///
/// Bytes that are not valid UTF-8 are replaced, for callers that check files read
/// by tools that do the same.
///
/// # Errors
///
/// `AigentError::Parse` if the path is not a regular file, is too large or cannot
/// be read.
pub(crate) fn read_regular_file_lossy(path: &Path) -> Result<String> {
    let fail = |message: String| AigentError::Parse { message };
    if !is_regular_file(path) {
        return Err(fail("not a regular file".to_string()));
    }
    let file = std::fs::File::open(path).map_err(|e| fail(format!("cannot read the file: {e}")))?;
    let mut bytes = Vec::new();
    // One byte over the limit is enough to know that the file is too large.
    file.take(MAX_FILE_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(format!("cannot read the file: {e}")))?;
    if bytes.len() as u64 > MAX_FILE_SIZE {
        return Err(fail("the file exceeds the 1 MiB size limit".to_string()));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Replaces the text of a regular file, without following a symlink.
///
/// `old` is the text that the new one was made from. When the file holds anything
/// else by now, or is not valid UTF-8, nothing is written.
///
/// # Errors
///
/// `AigentError::Io` if the path is not a regular file, its content is not `old`, or
/// it cannot be written.
pub(crate) fn rewrite_regular_file(path: &Path, old: &str, new: &str) -> Result<()> {
    let fail = |message: &str| Err(AigentError::Io(std::io::Error::other(message)));
    if !is_regular_file(path) {
        return fail("no longer a regular file");
    }
    // One handle for the comparison and the write, so that both see the same file.
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes != old.as_bytes() {
        return fail(if std::str::from_utf8(&bytes).is_err() {
            "not changed, because the file is not valid UTF-8"
        } else {
            "not changed, because the file was edited in the meantime"
        });
    }
    file.rewind()?;
    file.write_all(new.as_bytes())?;
    file.set_len(new.len() as u64)?;
    Ok(())
}

/// Writes a new file, executable on Unix if asked.
///
/// # Errors
///
/// `AigentError::Io` if there is anything at `path`, also a dangling symlink, or if
/// the file cannot be written.
pub(crate) fn create_new_file(path: &Path, content: &str, executable: bool) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o777);
    }
    #[cfg(not(unix))]
    let _ = executable;
    options.open(path)?.write_all(content.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn is_regular_file_true_for_regular_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("test.txt");
        fs::write(&file, "hello").unwrap();
        assert!(is_regular_file(&file));
    }

    #[test]
    fn is_regular_file_false_for_directory() {
        let dir = tempdir().unwrap();
        assert!(!is_regular_file(dir.path()));
    }

    #[test]
    fn is_regular_file_false_for_nonexistent() {
        let path = Path::new("/nonexistent/path/file.txt");
        assert!(!is_regular_file(path));
    }

    #[cfg(unix)]
    #[test]
    fn is_regular_file_false_for_symlink_to_file() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.txt");
        fs::write(&target, "hello").unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!is_regular_file(&link));
    }

    #[test]
    fn is_regular_dir_true_for_regular_dir() {
        let dir = tempdir().unwrap();
        let subdir = dir.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        assert!(is_regular_dir(&subdir));
    }

    #[test]
    fn is_regular_dir_false_for_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("test.txt");
        fs::write(&file, "hello").unwrap();
        assert!(!is_regular_dir(&file));
    }

    #[test]
    fn is_regular_dir_false_for_nonexistent() {
        let path = Path::new("/nonexistent/path/dir");
        assert!(!is_regular_dir(path));
    }

    #[cfg(unix)]
    #[test]
    fn is_regular_dir_false_for_symlink_to_dir() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target_dir");
        fs::create_dir(&target).unwrap();
        let link = dir.path().join("link_dir");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!is_regular_dir(&link));
    }

    #[cfg(unix)]
    #[test]
    fn is_symlink_true_for_symlink() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.txt");
        fs::write(&target, "hello").unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(is_symlink(&link));
    }

    #[test]
    fn is_symlink_false_for_regular_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("test.txt");
        fs::write(&file, "hello").unwrap();
        assert!(!is_symlink(&file));
    }

    #[test]
    fn is_symlink_false_for_regular_dir() {
        let dir = tempdir().unwrap();
        let subdir = dir.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        assert!(!is_symlink(&subdir));
    }

    #[test]
    fn is_symlink_false_for_nonexistent() {
        let path = Path::new("/nonexistent/path/file.txt");
        assert!(!is_symlink(path));
    }

    #[test]
    fn read_regular_file_lossy_replaces_invalid_bytes() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("a.md");
        fs::write(&file, b"caf\xe9\n").unwrap();
        assert_eq!(read_regular_file_lossy(&file).unwrap(), "caf\u{fffd}\n");
    }

    #[test]
    fn read_regular_file_lossy_checks_size_and_kind() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("a.md");
        fs::write(&file, vec![b'a'; MAX_FILE_SIZE as usize]).unwrap();
        assert!(read_regular_file_lossy(&file).is_ok());
        fs::write(&file, vec![b'a'; MAX_FILE_SIZE as usize + 1]).unwrap();
        assert!(read_regular_file_lossy(&file).is_err());
        assert!(read_regular_file_lossy(dir.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn read_regular_file_lossy_rejects_symlink() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.md");
        fs::write(&target, "hello").unwrap();
        let link = dir.path().join("link.md");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(read_regular_file_lossy(&link).is_err());
    }

    #[test]
    fn rewrite_regular_file_needs_the_old_text() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("a.yaml");
        fs::write(&file, "long text\n").unwrap();
        assert!(rewrite_regular_file(&file, "other\n", "new\n").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "long text\n");
        rewrite_regular_file(&file, "long text\n", "new\n").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
        assert!(rewrite_regular_file(dir.path(), "", "x").is_err());
        assert!(rewrite_regular_file(&dir.path().join("b"), "", "x").is_err());
    }

    #[test]
    fn create_new_file_never_replaces() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("a.sh");
        create_new_file(&file, "one", true).unwrap();
        assert!(create_new_file(&file, "two", true).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "one");
    }

    #[cfg(unix)]
    #[test]
    fn writers_do_not_follow_symlinks() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target");
        fs::write(&target, "old").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(rewrite_regular_file(&link, "old", "new").is_err());
        assert!(create_new_file(&link, "new", false).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");

        let dangling = dir.path().join("dangling");
        let missing = dir.path().join("missing");
        std::os::unix::fs::symlink(&missing, &dangling).unwrap();
        assert!(create_new_file(&dangling, "new", false).is_err());
        assert!(!missing.exists());
    }

    #[cfg(windows)]
    #[test]
    fn helpers_classify_file_symlink_on_windows() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.txt");
        fs::write(&target, "hello").unwrap();
        let link = dir.path().join("link.txt");
        if std::os::windows::fs::symlink_file(&target, &link).is_err() {
            // Symlink creation needs developer mode or elevation.
            eprintln!("skipping: cannot create symlinks on this machine");
            return;
        }
        assert!(!is_regular_file(&link));
        assert!(is_symlink(&link));
        assert!(is_regular_file(&target));
        assert!(!is_symlink(&target));
    }

    #[cfg(windows)]
    #[test]
    fn helpers_classify_dir_symlink_on_windows() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let link = dir.path().join("link");
        if std::os::windows::fs::symlink_dir(&target, &link).is_err() {
            eprintln!("skipping: cannot create symlinks on this machine");
            return;
        }
        assert!(!is_regular_dir(&link));
        assert!(is_symlink(&link));
        assert!(is_regular_dir(&target));
    }
}
