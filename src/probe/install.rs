//! Installs a copy of a skill for the trials of one run, and removes it afterwards.
//!
//! The copy goes to `<temp>/aigent-probe-<16-hex>/project/.claude/skills/<name>-<8-hex>/`, with the
//! `name` in the frontmatter changed to match. All trials of a run share it: nothing that the model
//! asks for is run, so they cannot change it, and with one copy per trial each model would see all
//! of them.
//!
//! With `--in-project <dir>` the copy goes to `<dir>/.claude/skills/<name>-<8-hex>/` instead. That is
//! the user's directory, so nothing there is removed unless it is certainly a copy that aigent made:
//! a file in the copy, [`MARKER`], holds its name and that of the machine, and the running aigent
//! holds a lock on that file. The system releases the lock however the process ends. A copy whose
//! lock is free was left behind by an aigent that was killed, and the next run in the project
//! removes it. On a file system that several machines share, a lock may look free on the others.

use std::collections::hash_map::RandomState;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use super::process;
use crate::assembler::MAX_RECURSION_DEPTH;
use crate::errors::{AigentError, Result};
use crate::fs_util::{is_regular_dir, is_regular_file, is_symlink};
use crate::models::SkillProperties;
use crate::parser::{
    find_skill_md, parse_frontmatter, read_file_checked, read_properties, MAX_FILE_SIZE,
};

/// Longest skill name the specification allows.
const MAX_NAME_LENGTH: usize = 64;

/// Entries at the top of a skill that are not copied: the files that hold the queries with the
/// expected answers, the repository and the project settings if the skill is a project itself, and
/// what [`MarkedDir`] writes.
const LEFT_OUT: [&str; 5] = ["evals", "tests.yml", ".git", ".gitignore", MARKER];

/// Directories that are not copied at any level, because Claude Code may take them for
/// configuration of the session: settings and skills, and the manifest that makes a skill
/// directory a plugin with hooks and MCP servers of its own. The skill is input that may come from
/// anybody, and nothing of it may run in the trials.
const CONFIGURATION: [&str; 2] = [".claude", ".claude-plugin"];

/// File in a copy in a project that tells who made it. See the module docs.
const MARKER: &str = ".aigent-probe";

/// A skill installed for one run. Dropping it removes the copy.
#[derive(Debug)]
pub(super) struct Install {
    /// The unique name the skill is installed under. No other part of its path is equal to it.
    pub(super) name: String,
    /// The directory to run `claude` in.
    pub(super) project: PathBuf,
    /// The settings file for `claude --settings`. It is outside `project`.
    pub(super) settings: PathBuf,
    /// Files that were not copied because of their size.
    pub(super) too_large: Vec<PathBuf>,
    _copy: Option<ProjectCopy>,
    _temp: OwnedDir,
}

impl Install {
    /// Installs `skill_dir` in `project`, or in a new temporary directory. `eval_set` is the file
    /// the queries came from, which is left out if it is in the skill.
    ///
    /// # Errors
    ///
    /// Returns an error if the skill cannot be read or copied, or if [`check_project`] fails.
    pub(super) fn new(
        skill_dir: &Path,
        props: &SkillProperties,
        eval_set: Option<&Path>,
        project: Option<&Path>,
    ) -> Result<Self> {
        let name = unique_name(&props.name)?;
        let content = Content::read(skill_dir, &props.name, &name, eval_set)?;
        // The longer suffix keeps this name different from the skill's.
        let temp = std::env::temp_dir().join(format!("aigent-probe-{:016x}", random()));
        let temp = OwnedDir::create(temp.clone())
            .map_err(|e| probe_error(format!("cannot create {}: {e}", temp.display())))?;
        let (project, copy) = match project {
            Some(project) => {
                check_project(project)?;
                let copy = ProjectCopy::create(project, &name)?;
                // Relative to the working directory of aigent, which `claude` does not have.
                let absolute =
                    std::path::absolute(project).map_err(io_error("resolve", project))?;
                (absolute, Some(copy))
            }
            None => {
                let project = temp.0.join("project");
                let dir = skills_dir(&project).join(&name);
                std::fs::create_dir_all(&dir).map_err(io_error("create", &dir))?;
                (project, None)
            }
        };
        content.write(&skills_dir(&project).join(&name))?;

        let settings = temp.0.join("settings.json");
        std::fs::write(&settings, settings_json(&props.name)?.to_string())
            .map_err(io_error("write", &settings))?;
        Ok(Self {
            name,
            project,
            settings,
            too_large: content.too_large,
            _copy: copy,
            _temp: temp,
        })
    }
}

fn skills_dir(project: &Path) -> PathBuf {
    project.join(".claude").join("skills")
}

/// Checks that a copy can be installed in a project. Changes nothing.
///
/// # Errors
///
/// Returns an error if the directory is not a project with a `.claude` directory, if it is the
/// user's home directory, whose `.claude` holds the personal skills, or if `.claude` or
/// `.claude/skills` is a symbolic link.
pub(super) fn check_project(project: &Path) -> Result<()> {
    let refuse = |reason: &str| {
        let project = project.display();
        Err(probe_error(format!(
            "cannot install in project {project}: {reason}"
        )))
    };
    let config = project.join(".claude");
    if !project.is_dir() {
        return refuse("it is not a directory");
    }
    if is_symlink(&config) || is_symlink(&skills_dir(project)) {
        return refuse("its .claude or .claude/skills is a symbolic link");
    }
    if !is_regular_dir(&config) {
        return refuse("it has no .claude directory");
    }
    if skills_dir(project).exists() && !is_regular_dir(&skills_dir(project)) {
        return refuse("its .claude/skills is not a directory");
    }
    let personal = [
        std::env::home_dir().map(|home| home.join(".claude")),
        std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
    ];
    let config = config
        .canonicalize()
        .map_err(io_error("resolve", &config))?;
    let same = |dir: PathBuf| dir.canonicalize().is_ok_and(|dir| dir == config);
    if personal.into_iter().flatten().any(same) {
        return refuse("its .claude directory holds your personal skills, not those of a project");
    }
    Ok(())
}

/// Removes the copies in a project that a killed aigent has left behind, and returns their paths.
pub(super) fn sweep(project: &Path) -> Result<Vec<PathBuf>> {
    let skills = skills_dir(project);
    let entries = match std::fs::read_dir(&skills) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_error("read", &skills)(e)),
    };
    let mut swept = Vec::new();
    for entry in entries {
        let dir = entry.map_err(io_error("read", &skills))?.path();
        if let Some(lock) = lock_left_behind(&dir) {
            // With the lock, so that no other run does the same.
            let mut removed = std::fs::remove_dir_all(&dir);
            drop(lock);
            if removed.is_err() {
                // Some file systems of Windows do not remove a file that is open.
                removed = std::fs::remove_dir_all(&dir);
            }
            if removed.is_ok() {
                swept.push(dir);
            }
        }
    }
    Ok(swept)
}

/// Returns the locked marker of a directory that is certainly a copy made on this machine by an
/// aigent that is gone. In doubt, it is not.
fn lock_left_behind(dir: &Path) -> Option<File> {
    let marker = dir.join(MARKER);
    let name = dir.file_name()?.to_str()?;
    split_unique(name)?;
    if !is_regular_dir(dir) || !is_regular_file(&marker) {
        return None;
    }
    let expected = marker_content(name, &process::host_name()?);
    let mut lock = File::open(&marker).ok()?;
    lock.try_lock().ok()?;
    // Read with the same handle, as Windows lets no other one read a locked file.
    let mut content = String::new();
    let limit = expected.len() as u64 + 1;
    Read::by_ref(&mut lock)
        .take(limit)
        .read_to_string(&mut content)
        .ok()?;
    (content == expected).then_some(lock)
}

/// The names make the marker useless in a directory that somebody has copied or renamed to keep,
/// and on another machine.
fn marker_content(name: &str, host: &str) -> String {
    format!(
        "{name}\n{host}\nMade by 'aigent --in-project' for its trials, and removed at the end.\n"
    )
}

/// Splits a name that [`unique_name`] may have made into its start and its 8 hex digits.
fn split_unique(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('-')
        .filter(|(_, suffix)| suffix.len() == 8 && suffix.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Whether two names may be those of copies of the same skill.
pub(super) fn same_start(one: &str, other: &str) -> bool {
    let start = |name| split_unique(name).map(|(start, _)| start);
    start(one).is_some() && start(one) == start(other)
}

/// The directory of a copy in a project. Dropping it removes what was made for it.
#[derive(Debug)]
struct ProjectCopy {
    // Dropped in this order: the copy first, then the directory it is in.
    _dir: MarkedDir,
    _skills: Option<EmptyDir>,
}

impl ProjectCopy {
    fn create(project: &Path, name: &str) -> Result<Self> {
        let skills = skills_dir(project);
        let mut tries = 0;
        loop {
            match Self::try_create(&skills, name) {
                Err(AigentError::Io(e)) if tries < MAX_TRIES && may_be_removal(&e) => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                result => return result,
            }
        }
    }

    fn try_create(skills: &Path, name: &str) -> Result<Self> {
        let made = match std::fs::create_dir(skills) {
            Ok(()) => Some(EmptyDir(skills.to_path_buf())),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
            Err(e) => return Err(io_error("create", skills)(e)),
        };
        Ok(Self {
            _dir: MarkedDir::create(skills, name)?,
            _skills: made,
        })
    }
}

/// How often to try again, 5 ms apart, so that a real fault is still reported within half a second.
const MAX_TRIES: usize = 100;

/// Whether the error may come from another run that has just ended and is removing the directory
/// the copies are in, as it was empty. Systems report that differently: usually as not found, but
/// macOS also as an invalid argument, and Windows as a denied access.
fn may_be_removal(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidInput, NotFound, PermissionDenied};
    matches!(error.kind(), NotFound | InvalidInput | PermissionDenied)
}

/// A directory in a project that holds a [`MARKER`]. Dropping it removes it with everything in it.
#[derive(Debug)]
struct MarkedDir {
    lock: Option<File>,
    dir: OwnedDir,
}

impl MarkedDir {
    fn create(skills: &Path, name: &str) -> Result<Self> {
        let path = skills.join(name);
        let dir = OwnedDir::create(path.clone()).map_err(io_error("create", &path))?;
        // The marker gets its name only when it is locked, or another aigent could take it for one
        // that was left behind.
        let unlocked = dir.0.join(format!("{MARKER}.new"));
        let mut lock = File::create_new(&unlocked).map_err(io_error("create", &unlocked))?;
        // Without a known host it never matches.
        let host = process::host_name().unwrap_or_default();
        lock.write_all(marker_content(name, &host).as_bytes())
            .map_err(io_error("write", &unlocked))?;
        lock.try_lock()
            .map_err(|e| probe_error(format!("cannot lock {}: {e}", unlocked.display())))?;
        std::fs::rename(&unlocked, dir.0.join(MARKER)).map_err(io_error("rename", &unlocked))?;
        // Keeps the copy out of `git status`, which `claude` shows to the model.
        let ignore = dir.0.join(".gitignore");
        std::fs::write(&ignore, "*\n").map_err(io_error("write", &ignore))?;
        Ok(Self {
            lock: Some(lock),
            dir,
        })
    }
}

impl Drop for MarkedDir {
    fn drop(&mut self) {
        // The lock is held until the marker is gone, or another run could take this one for killed.
        // Where that does not work, as on some file systems of Windows, `OwnedDir` does the rest.
        if std::fs::remove_dir_all(&self.dir.0).is_err() {
            self.lock = None;
        }
    }
}

/// A directory made by this process that others may use too. Dropping it removes it if it is empty.
#[derive(Debug)]
struct EmptyDir(PathBuf);

impl Drop for EmptyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Settings that make `claude` deny every tool call, so that nothing the model asks for is run.
///
/// The parser decides when a call is complete, which is just before it would run, so ending the
/// process then would be a race. The hook does not depend on it: hooks come before the permission
/// mode and the allow rules, and `onFailure` makes it deny also if no shell can be started. Deny
/// rules are no alternative, because `claude` does not tell the model about the tools they cover,
/// and the model would then choose among others. `scripts/check-tool-denial.py` checks all this
/// with the real CLI and a stub of the model.
const DENY_TOOLS: &str = include_str!("settings.json");

/// Settings for the trials. They have precedence over the user's and the project's.
fn settings_json(original: &str) -> Result<serde_json::Value> {
    let mut settings: serde_json::Value = serde_json::from_str(DENY_TOOLS)
        .map_err(|e| probe_error(format!("invalid settings for the trials: {e}")))?;
    // Hides the skill itself where the user has it installed, so that the copy does not compete
    // with it.
    settings["skillOverrides"] = serde_json::json!({original: "off"});
    Ok(settings)
}

/// Reads the properties of a skill and checks that it can be installed and that a trial can say
/// something about it.
///
/// # Errors
///
/// Returns an error if the skill cannot be read or copied, if its name cannot be changed or cannot
/// be the name of a directory, or if it keeps the model from calling it.
pub(super) fn read_skill(skill_dir: &Path) -> Result<SkillProperties> {
    let props = read_properties(skill_dir)?;
    Content::read(skill_dir, &props.name, &unique_name(&props.name)?, None)?;
    let hidden = props
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("disable-model-invocation"));
    if let Some(spelling) = hidden.and_then(spelling_of_true) {
        return Err(probe_error(format!(
            "skill '{}' has disable-model-invocation: {spelling}, so the model can never call it",
            props.name
        )));
    }
    Ok(props)
}

/// The value as it is written, if Claude Code reads it as true. Besides `true` that is `yes`, `on`
/// and `1`, which YAML 1.2 does not take for booleans, in any case and also in quotes.
fn spelling_of_true(value: &serde_yaml_ng::Value) -> Option<String> {
    use serde_yaml_ng::Value;
    let spelling = match value {
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.trim().to_string(),
        _ => return None,
    };
    let lower = spelling.to_ascii_lowercase();
    ["true", "yes", "on", "1"]
        .contains(&lower.as_str())
        .then_some(spelling)
}

/// `<name>-<8-hex>`, with the name cut where the result would be longer than a name may be.
fn unique_name(name: &str) -> Result<String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_".contains(c))
    {
        return Err(probe_error(format!(
            "cannot install a skill with the name '{name}'; see 'aigent validate'"
        )));
    }
    let start: String = name.chars().take(MAX_NAME_LENGTH - 9).collect();
    let suffix = random() as u32;
    Ok(format!("{}-{suffix:08x}", start.trim_end_matches('-')))
}

/// A random number, from the seed that std gets from the system for its hash maps.
fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// What a copy of a skill consists of. Symbolic links are left out, as they may point out of the
/// skill.
struct Content {
    skill_md: String,
    /// Paths in the skill, each after the directory it is in.
    entries: Vec<(PathBuf, Kind)>,
    root: PathBuf,
    too_large: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    File,
}

impl Content {
    /// Reads what there is to copy and checks that it can be copied. Changes nothing.
    fn read(
        skill_dir: &Path,
        old_name: &str,
        new_name: &str,
        eval_set: Option<&Path>,
    ) -> Result<Self> {
        let skill_md = find_skill_md(skill_dir).ok_or_else(|| AigentError::Parse {
            message: "SKILL.md not found in directory".to_string(),
        })?;
        let mut content = Self {
            skill_md: rename_skill(&read_file_checked(&skill_md)?, old_name, new_name)?,
            entries: Vec::new(),
            root: skill_dir.to_path_buf(),
            too_large: Vec::new(),
        };
        let eval_set = eval_set.and_then(|path| path.canonicalize().ok());
        content.add_entries(Path::new(""), 0, eval_set.as_deref())?;
        Ok(content)
    }

    fn add_entries(&mut self, dir: &Path, depth: usize, eval_set: Option<&Path>) -> Result<()> {
        let reading = self.root.join(dir);
        for entry in std::fs::read_dir(&reading).map_err(io_error("read", &reading))? {
            let name = entry.map_err(io_error("read", &reading))?.file_name();
            let left_out = LEFT_OUT.iter().any(|left_out| name == *left_out);
            let is_skill_md = name.eq_ignore_ascii_case("SKILL.md");
            // Windows and macOS find these names in any case.
            let configuration = CONFIGURATION
                .iter()
                .any(|configuration| name.eq_ignore_ascii_case(configuration));
            if configuration || (depth == 0 && (left_out || is_skill_md)) {
                continue;
            }
            let path = dir.join(&name);
            let from = self.root.join(&path);
            if is_regular_dir(&from) {
                if depth > MAX_RECURSION_DEPTH {
                    return Err(probe_error(format!(
                        "directories deeper than {MAX_RECURSION_DEPTH} levels: {}",
                        from.display()
                    )));
                }
                self.entries.push((path.clone(), Kind::Directory));
                self.add_entries(&path, depth + 1, eval_set)?;
            } else if is_regular_file(&from) {
                if eval_set.is_some() && from.canonicalize().ok().as_deref() == eval_set {
                    continue;
                }
                let metadata = from.symlink_metadata().map_err(io_error("read", &from))?;
                if metadata.len() > MAX_FILE_SIZE {
                    self.too_large.push(from);
                    continue;
                }
                std::fs::File::open(&from)
                    .map_err(|e| probe_error(format!("cannot read {}: {e}", from.display())))?;
                self.entries.push((path, Kind::File));
            }
        }
        Ok(())
    }

    fn write(&self, target: &Path) -> Result<()> {
        let skill_md = target.join("SKILL.md");
        std::fs::write(&skill_md, &self.skill_md).map_err(io_error("write", &skill_md))?;
        for (path, kind) in &self.entries {
            let to = target.join(path);
            match kind {
                Kind::Directory => std::fs::create_dir(&to).map_err(io_error("create", &to))?,
                Kind::File => {
                    let from = self.root.join(path);
                    std::fs::copy(&from, &to).map_err(|e| {
                        let to = to.display();
                        io_error("copy", &from)(std::io::Error::new(
                            e.kind(),
                            format!("to {to}: {e}"),
                        ))
                    })?;
                }
            }
        }
        Ok(())
    }
}

/// Changes the `name` in the frontmatter and nothing else, byte for byte.
fn rename_skill(content: &str, old: &str, new: &str) -> Result<String> {
    let mut offset = 0;
    let mut renamed = None;
    for line in content.split_inclusive('\n') {
        if let Some(value) = line.strip_prefix("name:") {
            if let Some(at) = value.find(old) {
                let start = offset + "name:".len() + at;
                let (before, after) = (&content[..start], &content[start + old.len()..]);
                renamed = Some(format!("{before}{new}{after}"));
            }
            break;
        }
        offset += line.len();
    }

    // The name may be written in a way that the search above does not read, such as with escapes.
    let (mut expected, body) = parse_frontmatter(content)?;
    expected.insert("name".to_string(), new.into());
    renamed
        .filter(|text| parse_frontmatter(text).is_ok_and(|parsed| parsed == (expected, body)))
        .ok_or_else(|| {
            probe_error(format!(
                "cannot change the name in SKILL.md; write it as a plain line 'name: {old}'"
            ))
        })
}

/// A directory made by this process. Dropping it removes it with everything in it.
#[derive(Debug)]
pub(super) struct OwnedDir(PathBuf);

impl OwnedDir {
    /// Creates a directory that only the user can open. It must not exist.
    fn create(path: PathBuf) -> std::io::Result<Self> {
        #[cfg_attr(not(unix), expect(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for OwnedDir {
    fn drop(&mut self) {
        // Windows may hold on to a directory for a moment after the processes in it were ended.
        let mut error = None;
        for _ in 0..20 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(e) => error = Some(e),
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if let Some(e) = error {
            // Not `eprintln`, which panics if the terminal is gone.
            let dir = self.0.display();
            let _ = writeln!(std::io::stderr(), "warning: cannot remove {dir}: {e}");
        }
    }
}

/// Adds what was tried and where to an I/O error, which by itself names no path. The kind stays, as
/// [`may_be_removal`] reads it.
fn io_error<'a>(what: &'a str, path: &'a Path) -> impl FnOnce(std::io::Error) -> AigentError + 'a {
    move |e| {
        let message = format!("cannot {what} {}: {e}", path.display());
        AigentError::Io(std::io::Error::new(e.kind(), message))
    }
}

pub(super) fn probe_error(message: String) -> AigentError {
    AigentError::Probe { message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    const SKILL: &str =
        "---\nname: my-skill\ndescription: Does my-skill things\n---\nname: my-skill\n";

    fn skill(dir: &Path, content: &str) -> SkillProperties {
        fs::write(dir.join("SKILL.md"), content).unwrap();
        read_skill(dir).unwrap()
    }

    /// Every file below `dir`, with `/` between directories.
    fn files(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, prefix: &str, found: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let name = format!("{prefix}{}", entry.file_name().to_str().unwrap());
                if entry.path().is_dir() {
                    walk(&entry.path(), &format!("{name}/"), found);
                } else {
                    found.push(name);
                }
            }
        }
        let mut found = Vec::new();
        walk(dir, "", &mut found);
        found.sort();
        found
    }

    #[test]
    fn names_are_unique_and_within_the_limit() {
        let name = unique_name("my-skill").unwrap();
        let suffix = name.strip_prefix("my-skill-").unwrap();
        assert_eq!(suffix.len(), 8);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(unique_name("my-skill").unwrap(), name);

        assert_eq!(unique_name(&"a".repeat(64)).unwrap().len(), 64);
        let cut = unique_name(&format!("{}-{}", "a".repeat(54), "b".repeat(9))).unwrap();
        assert!(cut.starts_with(&format!("{}-", "a".repeat(54))), "{cut}");
        assert!(!cut.contains("--"), "{cut}");

        for name in ["", "..", "a/b", "a\\b", "a:b", "a b"] {
            assert!(unique_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn only_the_name_in_the_frontmatter_changes() {
        for (old, new) in [
            (SKILL, SKILL.replacen("my-skill", "new-1", 1)),
            (
                "---\r\ndescription: D\r\nname: \"my-skill\"  # my-skill\r\n---\r\nBody",
                "---\r\ndescription: D\r\nname: \"new-1\"  # my-skill\r\n---\r\nBody".into(),
            ),
        ] {
            assert_eq!(rename_skill(old, "my-skill", "new-1").unwrap(), new);
        }
        for unreadable in [
            "---\n\"name\": my-skill\ndescription: D\n---\n",
            "---\nname: >-\n  my-skill\ndescription: D\n---\n",
            "---\nname: \"my\\x2dskill\"\ndescription: D\n---\n",
            // The first match is in the value of another key.
            "---\ndescription: |\n  x\nmeta: 'a\nname: my-skill'\n---\n",
        ] {
            let result = rename_skill(unreadable, "my-skill", "new-1");
            assert!(result.is_err(), "{unreadable}: {result:?}");
        }
    }

    #[test]
    fn the_copy_has_the_supporting_files_but_not_the_answers() {
        let dir = tempdir().unwrap();
        let props = skill(dir.path(), SKILL);
        for path in [
            "evals",
            "references/deep/evals",
            "references/.claude",
            ".git",
            ".claude-plugin",
            "references/.Claude-Plugin",
            "hooks",
        ] {
            fs::create_dir_all(dir.path().join(path)).unwrap();
        }
        for path in [
            "evals/evals.json",
            "tests.yml",
            ".git/config",
            "triggers.json",
            "references/guide.md",
            "references/deep/evals/kept.md",
            "references/.claude/settings.json",
            ".claude-plugin/plugin.json",
            "references/.Claude-Plugin/plugin.json",
            "hooks/hooks.json",
        ] {
            fs::write(dir.path().join(path), "x").unwrap();
        }
        let large = dir.path().join("references/large.bin");
        fs::write(&large, vec![0; MAX_FILE_SIZE as usize + 1]).unwrap();

        let eval_set = dir.path().join("triggers.json");
        let install = Install::new(dir.path(), &props, Some(&eval_set), None).unwrap();
        let skills = install.project.join(".claude/skills");
        let name = &install.name;
        assert_eq!(
            files(&install.project),
            [
                format!(".claude/skills/{name}/SKILL.md"),
                // Without the manifest, nothing loads these.
                format!(".claude/skills/{name}/hooks/hooks.json"),
                format!(".claude/skills/{name}/references/deep/evals/kept.md"),
                format!(".claude/skills/{name}/references/guide.md"),
            ]
        );
        assert_eq!(install.too_large, [large]);
        let copy = read_properties(&skills.join(name)).unwrap();
        assert_eq!(copy.name, *name);
        assert_eq!(copy.description, props.description);

        let others = skills.components().filter(|c| c.as_os_str() == &**name);
        assert_eq!(others.count(), 0);
        assert!(!install.settings.starts_with(&install.project));
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_not_followed() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("secret"), "x").unwrap();
        let dir = tempdir().unwrap();
        let props = skill(dir.path(), SKILL);
        symlink(outside.path(), dir.path().join("dir")).unwrap();
        symlink(outside.path().join("secret"), dir.path().join("file")).unwrap();

        let install = Install::new(dir.path(), &props, None, None).unwrap();
        assert_eq!(files(&install.project).len(), 1);

        // Nor are they when the directory is removed.
        let temp = install._temp.0.clone();
        assert_eq!(
            fs::metadata(&temp).unwrap().permissions().mode() & 0o777,
            0o700
        );
        symlink(outside.path(), temp.join("dir")).unwrap();
        drop(install);
        assert!(!temp.exists());
        assert!(outside.path().join("secret").exists());
    }

    #[test]
    fn the_copy_is_removed_on_a_panic_and_on_an_error() {
        let dir = tempdir().unwrap();
        let props = skill(dir.path(), SKILL);
        let install = Install::new(dir.path(), &props, None, None).unwrap();
        let temp = install._temp.0.clone();
        assert!(temp.exists());
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _install = install;
            panic!("on purpose");
        }));
        assert!(panicked.is_err());
        assert!(!temp.exists());

        let mut deep = dir.path().to_path_buf();
        for _ in 0..MAX_RECURSION_DEPTH + 2 {
            deep.push("d");
        }
        fs::create_dir_all(&deep).unwrap();
        for error in [
            Install::new(dir.path(), &props, None, None).unwrap_err(),
            // Also found without installing anything
            read_skill(dir.path()).unwrap_err(),
        ] {
            assert!(error.to_string().contains("deeper than"), "{error}");
        }
    }

    #[test]
    fn only_a_marked_copy_whose_owner_is_gone_is_swept() {
        let project = tempdir().unwrap();
        let skills = skills_dir(project.path());
        fs::create_dir_all(&skills).unwrap();
        let make = |name: &str, marker: Option<&str>| {
            let dir = skills.join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("SKILL.md"), SKILL).unwrap();
            if let Some(content) = marker {
                fs::write(dir.join(MARKER), content).unwrap();
            }
            dir
        };
        let host = process::host_name().unwrap();
        let of = |name: &str| marker_content(name, &host);
        let stale = make("my-skill-00000001", Some(&of("my-skill-00000001")));
        let kept = [
            make("my-skill-00000002", None),
            make("my-skill-00000003", Some("")),
            // A copy of a copy under another name
            make("my-skill-00000004", Some(&of("my-skill-00000001"))),
            make("my-skill", Some(&of("my-skill"))),
            // Left on another machine that shares the file system
            make(
                "my-skill-00000008",
                Some(&marker_content("my-skill-00000008", "elsewhere")),
            ),
            make("my-skill-0000000x", Some(&of("my-skill-0000000x"))),
        ];
        let running = MarkedDir::create(&skills, "my-skill-00000005").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // Links to a directory and to a marker that would be swept themselves
            let name = "my-skill-00000006";
            let outside = project.path().join(name);
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join(MARKER), of(name)).unwrap();
            symlink(&outside, skills.join(name)).unwrap();
            let dir = make("my-skill-00000007", None);
            let target = project.path().join("marker");
            fs::write(&target, of("my-skill-00000007")).unwrap();
            symlink(target, dir.join(MARKER)).unwrap();
        }

        assert_eq!(sweep(project.path()).unwrap(), [stale.as_path()]);
        assert!(!stale.exists());
        assert!(kept.iter().all(|dir| dir.join("SKILL.md").exists()));
        assert!(running.dir.0.join(MARKER).exists());
        #[cfg(unix)]
        {
            assert!(skills.join("my-skill-00000006").join(MARKER).exists());
            assert!(skills.join("my-skill-00000007").exists());
        }

        let dir = running.dir.0.clone();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _running = running;
            panic!("on purpose");
        }));
        assert!(panicked.is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn runs_that_start_and_end_together_do_not_disturb_each_other() {
        let project = tempdir().unwrap();
        fs::create_dir(project.path().join(".claude")).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let name = unique_name("my-skill").unwrap();
                        assert!(sweep(project.path()).unwrap().is_empty());
                        let copy = ProjectCopy::create(project.path(), &name).unwrap();
                        let marker = skills_dir(project.path()).join(&name).join(MARKER);
                        assert!(marker.exists());
                        drop(copy);
                        assert!(!marker.exists());
                    }
                });
            }
        });
        let _ = fs::remove_dir(skills_dir(project.path()));
        assert_eq!(files(project.path()).len(), 0);
        assert!(!skills_dir(project.path()).exists());

        // On its own, a run also removes the directory it made.
        drop(ProjectCopy::create(project.path(), "my-skill-00000001").unwrap());
        assert!(!skills_dir(project.path()).exists());
    }

    #[test]
    fn copies_of_the_same_skill_are_known_by_their_names() {
        assert!(same_start("a-b-00000001", "a-b-0000000f"));
        for (one, other) in [
            ("a-00000001", "b-00000001"),
            ("a", "a"),
            ("a", "a-00000001"),
        ] {
            assert!(!same_start(one, other), "{one}, {other}");
        }
    }

    #[test]
    fn a_skill_the_model_cannot_call_is_refused() {
        let dir = tempdir().unwrap();
        let with = |value: &str| {
            let line = format!("---\ndisable-model-invocation: {value}\n");
            fs::write(
                dir.path().join("SKILL.md"),
                SKILL.replacen("---\n", &line, 1),
            )
            .unwrap();
            read_skill(dir.path())
        };
        for value in ["true", "True", "yes", "YES", "on", "1", "\"true\"", "'on'"] {
            let error = with(value).unwrap_err().to_string();
            assert!(error.contains("never call it"), "{value}: {error}");
            let written = value.trim_matches(['"', '\'']).to_lowercase();
            let shown = error.to_lowercase().contains(&format!(": {written},"));
            assert!(shown, "{value}: {error}");
        }
        for value in [
            "false", "no", "off", "0", "10", "1.5", "[true]", "never", "~",
        ] {
            assert!(with(value).is_ok(), "{value}");
        }
    }

    #[test]
    fn errors_of_the_file_system_name_the_path() {
        let project = tempdir().unwrap();
        fs::create_dir(project.path().join(".claude")).unwrap();
        let skills = skills_dir(project.path());
        fs::write(&skills, "not a directory").unwrap();
        let shown = skills.display().to_string();
        // Windows may report a file in the place of a directory as not found, which is no error here.
        #[cfg(unix)]
        {
            let error = sweep(project.path()).unwrap_err().to_string();
            assert!(error.contains(&format!("cannot read {shown}: ")), "{error}");
        }
        let error = ProjectCopy::create(project.path(), "my-skill-00000001").unwrap_err();
        assert!(error.to_string().contains(&shown), "{error}");

        let dir = tempdir().unwrap();
        skill(dir.path(), SKILL);
        let content = Content::read(dir.path(), "my-skill", "my-skill-00000001", None).unwrap();
        let missing = project.path().join("missing");
        let error = content.write(&missing).unwrap_err().to_string();
        let shown = missing.join("SKILL.md").display().to_string();
        assert!(
            error.contains(&format!("cannot write {shown}: ")),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_of_the_skill_that_cannot_be_read_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        skill(dir.path(), SKILL);
        let closed = dir.path().join("references");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, PermissionsExt::from_mode(0o000)).unwrap();
        // The administrator can read it anyway.
        if fs::read_dir(&closed).is_err() {
            let error = read_skill(dir.path()).unwrap_err().to_string();
            let shown = closed.display();
            assert!(error.contains(&format!("cannot read {shown}: ")), "{error}");
        }
        fs::set_permissions(&closed, PermissionsExt::from_mode(0o755)).unwrap();
    }
}
