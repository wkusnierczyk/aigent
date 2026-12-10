//! Symlink-safe filesystem helpers.
//!
//! These helpers use `symlink_metadata()` instead of `metadata()` to avoid
//! following symlinks. This prevents symlink-based directory escape attacks
//! in security-sensitive paths like skill directory traversal.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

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

/// Replaces the text of a file, all of it or none of it.
///
/// `old` is the text that the new one was made from. When the file holds anything
/// else by now, or is not valid UTF-8, nothing is written. The new text goes to a
/// temporary file beside the target, with the target's permissions, which then
/// takes the target's place: an interruption or a full disk leaves the old file
/// whole. If `path` is a symlink to a regular file, that file is replaced and the
/// link stays.
///
/// # Errors
///
/// `AigentError::Io` if the path is not a file, its content is not `old`, or the
/// new file cannot be written or put in place.
pub fn replace_file_text(path: &Path, old: &str, new: &str) -> Result<()> {
    let fail = |message: &str| Err(AigentError::Io(std::io::Error::other(message)));
    let target = if is_symlink(path) {
        std::fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    if !is_regular_file(&target) {
        return fail("not a regular file");
    }
    let permissions = target.symlink_metadata()?.permissions();
    // Opened for writing as well: a file that may not be written stays as it is,
    // though a rename could replace it.
    let mut bytes = Vec::new();
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(&target)?
        .read_to_end(&mut bytes)?;
    if bytes != old.as_bytes() {
        return fail(if std::str::from_utf8(&bytes).is_err() {
            "not changed, because the file is not valid UTF-8"
        } else {
            "not changed, because the file was edited in the meantime"
        });
    }
    let (temporary, mut file) = create_temporary_beside(&target)?;
    // Permissions first: the text is never in a file more open than the target.
    let written = file
        .set_permissions(permissions)
        .and_then(|()| file.write_all(new.as_bytes()))
        .and_then(|()| file.sync_all());
    drop(file);
    let placed = written.and_then(|()| std::fs::rename(&temporary, &target));
    if placed.is_err() {
        // Best effort: the error that matters is the one from above.
        let _ = std::fs::remove_file(&temporary);
    }
    Ok(placed?)
}

/// Creates a new, empty file in the folder of `target`, under a name not in use,
/// on Unix readable and writable by the owner only.
fn create_temporary_beside(target: &Path) -> Result<(PathBuf, std::fs::File)> {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut last = None;
    for attempt in 0..16 {
        let temporary =
            target.with_file_name(format!(".{name}.{}.{attempt}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        // For the owner only, until it gets the permissions of the target.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(AigentError::Io(last.unwrap_or_else(|| {
        std::io::Error::other("no free name for a temporary file")
    })))
}

/// Replaces the text of a regular file, without following a symlink.
///
/// As [`replace_file_text`], except that a symlink is refused.
///
/// # Errors
///
/// `AigentError::Io` if the path is not a regular file, its content is not `old`, or
/// it cannot be written.
pub(crate) fn rewrite_regular_file(path: &Path, old: &str, new: &str) -> Result<()> {
    if !is_regular_file(path) {
        return Err(AigentError::Io(std::io::Error::other(
            "no longer a regular file",
        )));
    }
    replace_file_text(path, old, new)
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
    fn replace_file_text_leaves_no_temporary_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("SKILL.md");
        fs::write(&file, "old\n").unwrap();
        replace_file_text(&file, "old\n", "new\n").unwrap();
        assert!(replace_file_text(&file, "old\n", "other\n").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["SKILL.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn replace_file_text_keeps_permissions_and_a_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.md");
        fs::write(&target, "old").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.path().join("link.md");
        std::os::unix::fs::symlink("target.md", &link).unwrap();

        replace_file_text(&link, "old", "new").unwrap();
        assert!(is_symlink(&link), "the link is still a link");
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        let mode = fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);

        let dangling = dir.path().join("dangling.md");
        std::os::unix::fs::symlink("missing.md", &dangling).unwrap();
        assert!(replace_file_text(&dangling, "", "new").is_err());
        assert!(!dir.path().join("missing.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn replace_file_text_keeps_the_old_file_when_it_cannot_write() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let file = dir.path().join("SKILL.md");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let result = replace_file_text(&file, "old", "new");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        if result.is_ok() {
            // Root may write anywhere: nothing to check.
            return;
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "old");
    }

    #[cfg(unix)]
    #[test]
    fn temporary_file_starts_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let (temporary, _file) = create_temporary_beside(&dir.path().join("SKILL.md")).unwrap();
        let mode = fs::metadata(&temporary).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[cfg(unix)]
    #[test]
    fn replace_file_text_leaves_a_read_only_file_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let file = dir.path().join("SKILL.md");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        if OpenOptions::new().write(true).open(&file).is_ok() {
            return; // root
        }
        assert!(replace_file_text(&file, "old", "new").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "old");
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
