//! Installs a copy of a skill for the trials of one run, and removes it afterwards.
//!
//! The copy goes to `<temp>/aigent-probe-<16-hex>/project/.claude/skills/<name>-<8-hex>/`, with the
//! `name` in the frontmatter changed to match. All trials of a run share it: nothing that the model
//! asks for is run, so they cannot change it, and with one copy per trial each model would see all
//! of them.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::assembler::MAX_RECURSION_DEPTH;
use crate::errors::{AigentError, Result};
use crate::fs_util::{is_regular_dir, is_regular_file};
use crate::models::SkillProperties;
use crate::parser::{
    find_skill_md, parse_frontmatter, read_file_checked, read_properties, MAX_FILE_SIZE,
};

/// Longest skill name the specification allows.
const MAX_NAME_LENGTH: usize = 64;

/// Entries at the top of a skill that are not copied: the files that hold the queries with the
/// expected answers, and the repository if the skill is one.
const LEFT_OUT: [&str; 3] = ["evals", "tests.yml", ".git"];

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
    _temp: OwnedDir,
}

impl Install {
    /// Installs `skill_dir` in a new temporary directory. `eval_set` is the file the queries came
    /// from, which is left out if it is in the skill.
    ///
    /// # Errors
    ///
    /// Returns an error if the skill cannot be read or copied, or if the model could never call it.
    pub(super) fn temporary(
        skill_dir: &Path,
        props: &SkillProperties,
        eval_set: Option<&Path>,
    ) -> Result<Self> {
        let name = unique_name(&props.name)?;
        let content = Content::read(skill_dir, &props.name, &name, eval_set)?;
        // The longer suffix keeps this name different from the skill's.
        let temp =
            OwnedDir::create(std::env::temp_dir().join(format!("aigent-probe-{:016x}", random())))?;
        let project = temp.0.join("project");
        let target = project.join(".claude").join("skills").join(&name);
        std::fs::create_dir_all(&target)?;
        content.write(&target)?;

        let settings = temp.0.join("settings.json");
        std::fs::write(&settings, settings_json(&props.name)?.to_string())?;
        Ok(Self {
            name,
            project,
            settings,
            too_large: content.too_large,
            _temp: temp,
        })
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
    if hidden == Some(&serde_yaml_ng::Value::Bool(true)) {
        return Err(probe_error(format!(
            "skill '{}' has disable-model-invocation: true, so the model can never call it",
            props.name
        )));
    }
    Ok(props)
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
        for entry in std::fs::read_dir(self.root.join(dir))? {
            let name = entry?.file_name();
            let left_out = LEFT_OUT.iter().any(|left_out| name == *left_out);
            let is_skill_md = name.eq_ignore_ascii_case("SKILL.md");
            // The settings and skills in a `.claude` at any level may apply to the session.
            if name == ".claude" || (depth == 0 && (left_out || is_skill_md)) {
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
                if from.symlink_metadata()?.len() > MAX_FILE_SIZE {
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
        std::fs::write(target.join("SKILL.md"), &self.skill_md)?;
        for (path, kind) in &self.entries {
            let to = target.join(path);
            match kind {
                Kind::Directory => std::fs::create_dir(to)?,
                Kind::File => {
                    std::fs::copy(self.root.join(path), to)?;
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
    fn create(path: PathBuf) -> Result<Self> {
        #[cfg_attr(not(unix), expect(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .create(&path)
            .map_err(|e| probe_error(format!("cannot create {}: {e}", path.display())))?;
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
        ] {
            fs::write(dir.path().join(path), "x").unwrap();
        }
        let large = dir.path().join("references/large.bin");
        fs::write(&large, vec![0; MAX_FILE_SIZE as usize + 1]).unwrap();

        let eval_set = dir.path().join("triggers.json");
        let install = Install::temporary(dir.path(), &props, Some(&eval_set)).unwrap();
        let skills = install.project.join(".claude/skills");
        let name = &install.name;
        assert_eq!(
            files(&install.project),
            [
                format!(".claude/skills/{name}/SKILL.md"),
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

        let install = Install::temporary(dir.path(), &props, None).unwrap();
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
        let install = Install::temporary(dir.path(), &props, None).unwrap();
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
            Install::temporary(dir.path(), &props, None).unwrap_err(),
            // Also found without installing anything
            read_skill(dir.path()).unwrap_err(),
        ] {
            assert!(error.to_string().contains("deeper than"), "{error}");
        }
    }

    #[test]
    fn a_skill_the_model_cannot_call_is_refused() {
        let dir = tempdir().unwrap();
        let hidden = SKILL.replacen("---\n", "---\ndisable-model-invocation: true\n", 1);
        fs::write(dir.path().join("SKILL.md"), hidden).unwrap();
        let error = read_skill(dir.path()).unwrap_err();
        assert!(error.to_string().contains("never call it"), "{error}");
    }
}
