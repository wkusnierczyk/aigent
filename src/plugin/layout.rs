//! Where the files of a plugin are.
//!
//! Claude Code reads the manifest from `.claude-plugin/plugin.json` and takes every
//! other path relative to the plugin root, the folder that holds `.claude-plugin/`.
//! The manifest is optional; without it, only the default locations count. See
//! <https://code.claude.com/docs/en/plugins-reference.md>.
//!
//! Nothing that resolves outside the plugin root is read, whether through `..` or
//! through a symlink.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::diagnostics::{Diagnostic, Severity, H012, P001, P006, P007, P011, P013, P014};
use crate::fs_util::{is_symlink, read_regular_file_lossy};

/// The folder that holds the manifest, and nothing else.
pub(crate) const MANIFEST_DIR: &str = ".claude-plugin";

const MANIFEST_FILE: &str = "plugin.json";

/// Levels of subfolders searched for agents and commands.
const MAX_DEPTH: usize = 10;

/// Default locations of components, besides those in [`PluginLayout`].
const OTHER_COMPONENTS: &[&str] = &[
    ".mcp.json",
    ".lsp.json",
    "bin",
    "monitors/monitors.json",
    "output-styles",
    "themes",
    "workflows",
];

/// A file or folder of a plugin.
#[derive(Debug, Clone)]
pub struct PluginFile {
    /// Where it is.
    pub path: PathBuf,
    /// Its path relative to the plugin root, with `/` between the parts.
    pub label: String,
}

/// The components of a plugin that aigent checks: those in the default locations and
/// those that the manifest names.
#[derive(Debug)]
pub struct PluginLayout {
    /// The plugin root.
    pub root: PathBuf,
    /// The manifest, if there is one.
    pub manifest: Option<PluginFile>,
    /// Hook files.
    pub hooks: Vec<PluginFile>,
    /// Hooks written in the manifest itself, each a map of events.
    pub inline_hooks: Vec<Value>,
    /// Agent files.
    pub agents: Vec<PluginFile>,
    /// Command files.
    pub commands: Vec<PluginFile>,
    /// Skill folders. The label of a skill in the plugin root is `SKILL.md`.
    pub skills: Vec<PluginFile>,
    /// Faults of the layout itself, each with the path it is about, among them the
    /// folders that were not searched (P014). Faults of the
    /// paths in the manifest are reported by
    /// [`validate_manifest`](crate::validate_manifest) instead.
    pub faults: Vec<(String, Diagnostic)>,
    /// The content of the manifest, or null.
    json: Value,
}

impl PluginLayout {
    /// Finds the components of the plugin in `dir`, the plugin root or its
    /// `.claude-plugin/` folder.
    #[must_use]
    pub fn read(dir: &Path) -> Self {
        let root = plugin_root(dir);
        let json = read_manifest(&root).unwrap_or_default();
        let manifest = find_manifest(&root);
        let mut layout = Self {
            json: Value::Null,
            manifest: None,
            hooks: Vec::new(),
            inline_hooks: Vec::new(),
            agents: Vec::new(),
            commands: Vec::new(),
            skills: Vec::new(),
            faults: Vec::new(),
            root,
        };
        if let Some(file) = manifest {
            if layout.is_readable(&file) {
                layout.manifest = Some(file);
            }
        }
        layout.find_hooks(&json);
        layout.agents = layout.find_markdown(&json, "agents");
        layout.commands = layout.find_markdown(&json, "commands");
        layout.find_skills(&json);
        layout.json = json;
        let has_links = layout.faults.iter().any(|(_, diag)| diag.code == P011);
        if layout.is_empty() && !has_links {
            let message = if layout.root.is_dir() {
                format!(
                    "no plugin in {}: neither {MANIFEST_DIR}/{MANIFEST_FILE} nor any component",
                    layout.root.display()
                )
            } else {
                format!("not a folder: {}", layout.root.display())
            };
            layout.faults.push((
                format!("{MANIFEST_DIR}/{MANIFEST_FILE}"),
                Diagnostic::new(Severity::Error, P001, message),
            ));
        }
        layout
    }

    /// True if the default folder of a component is scanned: it is inside the plugin
    /// and not replaced by a manifest key, as happens for agents and commands.
    pub(crate) fn scans_default(&self, component: &str) -> bool {
        (component == "skills" || self.json.get(component).is_none())
            && locate(&self.root, &self.root.join(component)) == Place::Inside
    }

    fn is_empty(&self) -> bool {
        let defaults = ["agents", "commands", "skills"];
        self.manifest.is_none()
            && self.hooks.is_empty()
            && self.skills.is_empty()
            && !defaults
                .iter()
                .chain(OTHER_COMPONENTS)
                .any(|name| self.root.join(name).exists())
    }

    /// The names of the commands when the manifest defines them as a map, where the key
    /// and not the file names the command. `None` for commands named after their files.
    pub(crate) fn mapped_command_names(&self) -> Option<Vec<&str>> {
        let commands = self.json.get("commands")?.as_object()?;
        Some(commands.keys().map(String::as_str).collect())
    }

    fn file(&self, label: &str) -> PluginFile {
        let parts = label.split('/').filter(|part| !part.is_empty());
        let mut path = self.root.clone();
        path.extend(parts);
        PluginFile {
            path,
            label: label.to_string(),
        }
    }

    /// False, with a fault, for a path that leads outside the plugin.
    fn is_readable(&mut self, file: &PluginFile) -> bool {
        let readable = locate(&self.root, &file.path) != Place::Outside;
        if !readable {
            self.faults
                .push((file.label.clone(), leads_outside(&file.label)));
        }
        readable
    }

    /// The default file and those in the manifest are both loaded.
    fn find_hooks(&mut self, manifest: &Value) {
        let default = self.file("hooks/hooks.json");
        // A broken symlink is kept, so that the hook check reports it.
        if (default.path.exists() || is_symlink(&default.path)) && self.is_readable(&default) {
            self.hooks.push(default);
        }
        let field = &HOOKS;
        for entry in entries(manifest, field) {
            match entry {
                Entry::Inline(events) => self.inline_hooks.push(events.clone()),
                Entry::Path(path) if check_path(&self.root, field, path).is_ok() => {
                    let file = self.file(&label(path));
                    self.hooks.push(file);
                }
                _ => {}
            }
        }
        dedup(&mut self.hooks);

        let misplaced = self.root.join("hooks.json");
        let is_loaded = self.hooks.iter().any(|file| file.label == "hooks.json");
        if misplaced.exists() && !is_loaded {
            self.faults.push((
                "hooks.json".to_string(),
                Diagnostic::new(
                    Severity::Warning,
                    H012,
                    "Claude Code does not load hooks.json from the plugin root",
                )
                .with_suggestion("Move it to hooks/hooks.json"),
            ));
        }
    }

    /// Agents or commands. The manifest replaces the default folder.
    fn find_markdown(&mut self, manifest: &Value, component: &str) -> Vec<PluginFile> {
        let mut found = Vec::new();
        let field = FIELDS.iter().find(|field| field.name == component);
        match field.filter(|_| manifest.get(component).is_some()) {
            None => {
                let dir = self.file(component);
                if dir.path.is_dir() && self.is_readable(&dir) {
                    self.scan_markdown(&dir, 0, &mut found);
                }
            }
            Some(field) => {
                for entry in entries(manifest, field) {
                    let Entry::Path(path) = entry else { continue };
                    if check_path(&self.root, field, path).is_err() {
                        continue;
                    }
                    let file = self.file(&label(path));
                    if file.path.is_dir() {
                        self.scan_markdown(&file, 0, &mut found);
                    } else if has_extension(&file.path, "md") {
                        found.push(file);
                    }
                }
            }
        }
        dedup(&mut found);
        found
    }

    /// The names in a folder, sorted. A folder that cannot be listed gives none, and
    /// a fault that says so: what was not looked at must not pass as checked.
    fn list(&mut self, dir: &PluginFile) -> Vec<String> {
        names(&dir.path).unwrap_or_else(|e| {
            self.skip(
                dir,
                Severity::Error,
                &format!("the folder cannot be read: {e}"),
            );
            Vec::new()
        })
    }

    /// Records that a folder was left out, and why.
    fn skip(&mut self, dir: &PluginFile, severity: Severity, why: &str) {
        let label = if dir.label.is_empty() {
            "."
        } else {
            dir.label.as_str()
        };
        let message = format!("`{label}` was not checked: {why}");
        self.faults
            .push((label.to_string(), Diagnostic::new(severity, P014, message)));
    }

    /// Lists the `.md` files in a folder and its subfolders, without following links
    /// to folders.
    fn scan_markdown(&mut self, dir: &PluginFile, depth: usize, found: &mut Vec<PluginFile>) {
        if depth > MAX_DEPTH {
            let why = format!("it lies deeper than {MAX_DEPTH} levels of subfolders");
            self.skip(dir, Severity::Warning, &why);
            return;
        }
        for name in self.list(dir) {
            let file = self.file(&join(&dir.label, &name));
            if file.path.is_dir() {
                if self.is_readable(&file) && !is_symlink(&file.path) {
                    self.scan_markdown(&file, depth + 1, found);
                }
            } else if has_extension(&file.path, "md") && self.is_readable(&file) {
                found.push(file);
            }
        }
    }

    /// The manifest adds to the default folder. Without either, a SKILL.md in the
    /// plugin root makes the plugin a single skill.
    fn find_skills(&mut self, manifest: &Value) {
        let default = self.file("skills");
        let is_listed = manifest.get("skills").is_some();
        if default.path.is_dir() {
            if self.is_readable(&default) {
                self.scan_skills(&default);
            }
        } else if !is_listed {
            let root = self.file("");
            if is_skill(&root.path) {
                self.add_skill(root);
            }
        }
        for entry in entries(manifest, &SKILLS) {
            let Entry::Path(path) = entry else { continue };
            if check_path(&self.root, &SKILLS, path).is_err() {
                continue;
            }
            let dir = self.file(&label(path));
            if is_skill(&dir.path) {
                self.add_skill(dir);
            } else {
                self.scan_skills(&dir);
            }
        }
        dedup(&mut self.skills);
    }

    fn scan_skills(&mut self, dir: &PluginFile) {
        for name in self.list(dir) {
            let skill = self.file(&join(&dir.label, &name));
            if !(skill.path.is_dir() && self.is_readable(&skill)) {
                continue;
            }
            if is_skill(&skill.path) {
                self.add_skill(skill);
            } else if let Err(e) = names(&skill.path) {
                // It may well hold a SKILL.md.
                self.skip(
                    &skill,
                    Severity::Error,
                    &format!("the folder cannot be read: {e}"),
                );
            }
        }
    }

    fn add_skill(&mut self, mut skill: PluginFile) {
        if skill.label.is_empty() {
            skill.label = "SKILL.md".to_string();
        }
        self.skills.push(skill);
    }
}

/// The plugin root that a path given by the user means: the parent of a
/// `.claude-plugin` folder, and the path itself otherwise.
pub(crate) fn plugin_root(dir: &Path) -> PathBuf {
    let is_manifest_dir = |dir: &Path| dir.file_name().is_some_and(|name| name == MANIFEST_DIR);
    if is_manifest_dir(dir) {
        return match dir.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
    }
    // A path such as `.` has no name of its own.
    let is_unnamed = dir.file_name().is_none();
    if is_unnamed && dir.canonicalize().is_ok_and(|dir| is_manifest_dir(&dir)) {
        return dir.join("..");
    }
    dir.to_path_buf()
}

/// The plugin root that a manifest at `path` belongs to.
pub(crate) fn root_of_manifest(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => plugin_root(parent),
        _ => plugin_root(Path::new(".")),
    }
}

/// Locates the manifest of the plugin in `root`: the standard one or, failing that,
/// a `plugin.json` in the root, which Claude Code ignores.
pub(crate) fn find_manifest(root: &Path) -> Option<PluginFile> {
    let standard = PluginFile {
        path: root.join(MANIFEST_DIR).join(MANIFEST_FILE),
        label: format!("{MANIFEST_DIR}/{MANIFEST_FILE}"),
    };
    let misplaced = PluginFile {
        path: root.join(MANIFEST_FILE),
        label: MANIFEST_FILE.to_string(),
    };
    [standard, misplaced]
        .into_iter()
        .find(|file| file.path.exists() || is_symlink(&file.path))
}

/// Reads the manifest of the plugin in `root`. `None` if there is none, it is faulty
/// or it is a link that leads outside the plugin.
pub(crate) fn read_manifest(root: &Path) -> Option<Value> {
    let file = find_manifest(root)?;
    if locate(root, &file.path) != Place::Inside {
        return None;
    }
    let text = read_regular_file_lossy(&file.path.canonicalize().ok()?).ok()?;
    serde_json::from_str(&text).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Inside,
    Outside,
    Missing,
}

/// Where a path leads once its symlinks are resolved.
fn locate(root: &Path, path: &Path) -> Place {
    match (root.canonicalize(), path.canonicalize()) {
        (Ok(root), Ok(path)) if path.starts_with(&root) => Place::Inside,
        (Ok(_), Ok(_)) => Place::Outside,
        _ => Place::Missing,
    }
}

/// P011 as a warning: links between the plugins of one marketplace do load.
fn leads_outside(label: &str) -> Diagnostic {
    Diagnostic::new(
        Severity::Warning,
        P011,
        format!("\"{label}\" is not checked: it is a symlink that leads outside the plugin"),
    )
    .with_suggestion("Replace the link with a copy: an installed plugin does not load it")
}

/// What the paths of a manifest key must name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Folder,
    /// A file with one of these extensions.
    File(&'static [&'static str]),
    Any,
}

/// A manifest key that names components.
pub(crate) struct Field {
    pub(crate) name: &'static str,
    /// Where else the key can be.
    section: Option<&'static str>,
    kind: Kind,
    /// Whether the component can also be written in the manifest itself.
    inline: bool,
}

impl Field {
    const fn new(name: &'static str, kind: Kind, inline: bool) -> Self {
        Self {
            name,
            section: None,
            kind,
            inline,
        }
    }

    const fn experimental(name: &'static str, kind: Kind, inline: bool) -> Self {
        Self {
            name,
            section: Some("experimental"),
            kind,
            inline,
        }
    }
}

const HOOKS: Field = Field::new("hooks", Kind::File(&["json"]), true);
const SKILLS: Field = Field::new("skills", Kind::Folder, false);
pub(crate) const MCP_SERVERS: Field =
    Field::new("mcpServers", Kind::File(&["json", "mcpb", "dxt"]), true);

/// The manifest keys that hold component paths. `experimental.evals` is not one: it
/// follows rules of its own.
pub(crate) const FIELDS: &[Field] = &[
    Field::new("commands", Kind::Any, false),
    Field::new("agents", Kind::File(&["md"]), false),
    SKILLS,
    HOOKS,
    MCP_SERVERS,
    Field::new("lspServers", Kind::File(&["json"]), true),
    Field::new("outputStyles", Kind::Any, false),
    Field::new("workflows", Kind::Any, false),
    Field::experimental("themes", Kind::Any, false),
    Field::experimental("monitors", Kind::File(&["json"]), true),
];

/// One value of a manifest key.
pub(crate) enum Entry<'a> {
    Path(&'a str),
    Inline(&'a Value),
    /// Neither a path nor a definition that the key accepts.
    Invalid,
}

/// The values of a manifest key, whether it holds one or a list.
pub(crate) fn entries<'a>(manifest: &'a Value, field: &Field) -> Vec<Entry<'a>> {
    let section = field.section.and_then(|name| manifest.get(name));
    let Some(value) = section
        .and_then(|section| section.get(field.name))
        .or_else(|| manifest.get(field.name))
    else {
        return Vec::new();
    };
    let entry = |value: &'a Value| match value {
        Value::String(path) => Entry::Path(path),
        Value::Object(_) if field.inline => Entry::Inline(value),
        _ => Entry::Invalid,
    };
    match value {
        Value::Array(values) => values.iter().map(entry).collect(),
        Value::Object(commands) if field.name == "commands" => {
            commands.values().map(command).collect()
        }
        _ => vec![entry(value)],
    }
}

/// What a manifest key accepts, as a suggestion.
pub(crate) fn accepted_forms(field: &Field) -> &'static str {
    if field.name == "commands" {
        "Give a path, a list of paths, or a map of commands, each with `source` or `content`"
    } else if field.inline {
        "Give a path, an inline definition, or a list of either"
    } else {
        "Give a path or a list of paths"
    }
}

/// A command in the manifest has either a `source` file or inline `content`.
fn command(value: &Value) -> Entry<'_> {
    match (value.get("source"), value.get("content")) {
        (Some(Value::String(path)), None) => Entry::Path(path),
        (None, Some(Value::String(_))) => Entry::Inline(value),
        _ => Entry::Invalid,
    }
}

/// Checks a component path of the manifest by the rules of Claude Code: relative to
/// the plugin root, starting with `./`, inside the plugin, existing, and of the right
/// kind.
pub(crate) fn check_path(root: &Path, field: &Field, path: &str) -> Result<(), Diagnostic> {
    let name = field.name;
    let fault =
        |code, message: String| Diagnostic::new(Severity::Error, code, message).with_field(name);
    if name == MCP_SERVERS.name && path.starts_with("https://") {
        return Ok(());
    }
    if path.starts_with('/') || Path::new(path).is_absolute() {
        return Err(
            fault(P006, format!("`{name}` uses absolute path: \"{path}\""))
                .with_suggestion("Use a relative path (e.g., \"./my-commands\")"),
        );
    }
    // On every system, so that the result does not depend on it.
    if path.split(['/', '\\']).any(|part| part == "..") {
        return Err(fault(
            P011,
            format!("`{name}` contains path traversal: \"{path}\""),
        )
        .with_suggestion("Remove `..` components — paths must stay within the plugin directory"));
    }
    let is_root = name == SKILLS.name && path == ".";
    if !(path.starts_with("./") || is_root) || path.contains('\\') {
        return Err(fault(
            P013,
            format!("`{name}` path must start with \"./\" and use forward slashes: \"{path}\""),
        )
        .with_suggestion("Write the path relative to the plugin root (e.g., \"./my-folder\")"));
    }
    let target = root.join(label(path));
    if let Kind::File(extensions) = field.kind {
        if !extensions.iter().any(|ext| has_extension(&target, ext)) {
            return Err(fault(
                P013,
                format!(
                    "`{name}` path must name a .{} file: \"{path}\"",
                    extensions.join(" or .")
                ),
            ));
        }
    }
    match locate(root, &target) {
        Place::Missing => Err(fault(
            P007,
            format!("`{name}` path does not exist: \"{path}\""),
        )),
        Place::Outside => Err(leads_outside(path).with_field(name)),
        Place::Inside => match field.kind {
            Kind::Folder if !target.is_dir() => Err(fault(
                P013,
                format!("`{name}` path must name a folder: \"{path}\""),
            )),
            Kind::File(_) if target.is_dir() => Err(fault(
                P013,
                format!("`{name}` path must name a file: \"{path}\""),
            )),
            _ => Ok(()),
        },
    }
}

/// A path of the manifest without its `.` parts.
fn label(path: &str) -> String {
    let parts = Path::new(path).components().filter_map(|part| match part {
        Component::Normal(part) => Some(part.to_string_lossy()),
        _ => None,
    });
    parts.collect::<Vec<_>>().join("/")
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// The names in a folder, sorted.
fn names(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|ext| ext == extension)
}

fn is_skill(dir: &Path) -> bool {
    dir.join("SKILL.md").exists()
}

/// Drops files that are listed twice, which the manifest may do.
fn dedup(files: &mut Vec<PluginFile>) {
    let mut seen = BTreeSet::new();
    files.retain(|file| seen.insert(file.path.canonicalize().unwrap_or(file.path.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::{tempdir, TempDir};

    fn plugin(files: &[(&str, &str)]) -> TempDir {
        let dir = tempdir().unwrap();
        for (path, content) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        dir
    }

    fn labels(files: &[PluginFile]) -> Vec<&str> {
        files.iter().map(|file| file.label.as_str()).collect()
    }

    fn codes(layout: &PluginLayout) -> Vec<(&str, &str)> {
        let faults = layout.faults.iter();
        faults
            .map(|(label, diag)| (label.as_str(), diag.code))
            .collect()
    }

    /// The code for a path in the manifest of a plugin with a few files.
    fn check(name: &str, path: &str) -> Option<&'static str> {
        let dir = plugin(&[("a/b.md", ""), ("a/c.json", "{}"), ("SKILL.md", "")]);
        let field = FIELDS.iter().find(|field| field.name == name).unwrap();
        check_path(dir.path(), field, path).err().map(|d| d.code)
    }

    #[test]
    fn default_locations() {
        let dir = plugin(&[
            (".claude-plugin/plugin.json", "{}"),
            ("hooks/hooks.json", "{}"),
            ("agents/one.md", ""),
            ("agents/team/two.md", ""),
            ("commands/db/migrate.md", ""),
            ("commands/notes.txt", ""),
            ("skills/s/SKILL.md", ""),
            ("skills/not-a-skill/README.md", ""),
            // Not loaded next to skills/.
            ("SKILL.md", ""),
        ]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(layout.manifest.unwrap().label, ".claude-plugin/plugin.json");
        assert_eq!(labels(&layout.hooks), ["hooks/hooks.json"]);
        assert_eq!(
            labels(&layout.agents),
            ["agents/one.md", "agents/team/two.md"]
        );
        assert_eq!(labels(&layout.commands), ["commands/db/migrate.md"]);
        assert_eq!(labels(&layout.skills), ["skills/s"]);
        assert!(layout.faults.is_empty());
    }

    #[test]
    fn manifest_replaces_agents_and_commands_and_adds_to_the_rest() {
        let dir = plugin(&[
            (
                ".claude-plugin/plugin.json",
                r#"{
                    "agents": "./more/agent.md",
                    "commands": { "a": { "source": "./more/cmd.md" }, "b": { "content": "Hi" } },
                    "skills": ["./more", "./single/", "./skills"],
                    "hooks": ["./more/h.json", "./hooks/hooks.json", { "Stop": [] }]
                }"#,
            ),
            ("hooks/hooks.json", "{}"),
            ("more/h.json", "{}"),
            ("more/agent.md", ""),
            ("more/cmd.md", ""),
            ("more/extra/SKILL.md", ""),
            ("single/SKILL.md", ""),
            ("skills/s/SKILL.md", ""),
            ("agents/unused.md", ""),
            ("commands/unused.md", ""),
        ]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(labels(&layout.agents), ["more/agent.md"]);
        assert_eq!(labels(&layout.commands), ["more/cmd.md"]);
        assert_eq!(labels(&layout.skills), ["skills/s", "more/extra", "single"]);
        assert_eq!(labels(&layout.hooks), ["hooks/hooks.json", "more/h.json"]);
        assert_eq!(layout.inline_hooks.len(), 1);
        assert!(!layout.scans_default("agents"));
        assert!(layout.scans_default("skills"));
    }

    #[test]
    fn skill_in_the_root() {
        let dir = plugin(&[("SKILL.md", "")]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(labels(&layout.skills), ["SKILL.md"]);
        assert_eq!(layout.skills[0].path, dir.path());

        for skills in [r#""./""#, r#"".""#] {
            let manifest = format!("{{ \"skills\": {skills} }}");
            let dir = plugin(&[
                (".claude-plugin/plugin.json", manifest.as_str()),
                ("skills/s/SKILL.md", ""),
                ("SKILL.md", ""),
            ]);
            let layout = PluginLayout::read(dir.path());
            assert_eq!(labels(&layout.skills), ["skills/s", "SKILL.md"], "{skills}");
        }
    }

    /// A folder that cannot be listed is a fault, not an empty folder.
    #[cfg(unix)]
    #[test]
    fn unreadable_folders_are_faults() {
        use std::os::unix::fs::PermissionsExt;
        let dir = plugin(&[
            (".claude-plugin/plugin.json", "{}"),
            ("agents/team/one.md", ""),
            ("commands/one.md", ""),
            ("skills/s/SKILL.md", ""),
            ("skills/t/SKILL.md", ""),
        ]);
        let locked = ["agents/team", "commands", "skills/t"];
        let set_mode = |mode| {
            for name in locked {
                let path = dir.path().join(name);
                fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        set_mode(0o000);
        if fs::read_dir(dir.path().join("commands")).is_ok() {
            return; // Run by a user whom permissions do not stop.
        }
        let layout = PluginLayout::read(dir.path());
        set_mode(0o755);
        assert_eq!(
            codes(&layout),
            [
                ("agents/team", P014),
                ("commands", P014),
                ("skills/t", P014)
            ]
        );
        assert!(layout.faults.iter().all(|(_, diag)| diag.is_error()));
        assert!(layout.faults[0].1.message.contains("cannot be read"));
        assert_eq!(labels(&layout.skills), ["skills/s"]);
    }

    #[test]
    fn folders_below_the_depth_limit_are_faults() {
        let deep = format!("agents/{}one.md", "d/".repeat(MAX_DEPTH + 1));
        let dir = plugin(&[("agents/top.md", ""), (&deep, "")]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(labels(&layout.agents), ["agents/top.md"]);
        let [(label, diag)] = layout.faults.as_slice() else {
            panic!("{:?}", layout.faults);
        };
        assert_eq!(
            *label,
            format!("agents/{}", "d/".repeat(MAX_DEPTH + 1)).trim_end_matches('/')
        );
        assert_eq!((diag.code, diag.severity), (P014, Severity::Warning));
        assert!(diag.message.contains("deeper than 10 levels"));

        // The last level that is searched.
        let deep = format!("agents/{}one.md", "d/".repeat(MAX_DEPTH));
        let dir = plugin(&[(&deep, "")]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(layout.agents.len(), 1);
        assert!(layout.faults.is_empty());
    }

    #[test]
    fn files_in_the_wrong_place() {
        let dir = plugin(&[("plugin.json", "{}"), ("hooks.json", "{}")]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(layout.manifest.as_ref().unwrap().label, "plugin.json");
        assert!(layout.hooks.is_empty());
        assert_eq!(codes(&layout), [("hooks.json", H012)]);

        // The manifest may name it.
        let dir = plugin(&[
            (
                ".claude-plugin/plugin.json",
                r#"{ "hooks": "./hooks.json" }"#,
            ),
            ("plugin.json", "not for Claude Code"),
            ("hooks.json", "{}"),
        ]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(
            layout.manifest.as_ref().unwrap().label,
            ".claude-plugin/plugin.json"
        );
        assert_eq!(labels(&layout.hooks), ["hooks.json"]);
        assert!(layout.faults.is_empty());
    }

    #[test]
    fn something_must_be_there() {
        let fault = |dir: &Path| {
            let layout = PluginLayout::read(dir);
            let [(_, diag)] = layout.faults.as_slice() else {
                panic!("{:?}", layout.faults);
            };
            assert!(diag.is_error());
            assert_eq!(diag.code, P001);
        };
        let dir = plugin(&[("README.md", "")]);
        fault(dir.path());
        fault(&dir.path().join("missing"));
        fault(&dir.path().join("README.md"));
        // A hooks.json in the root is not a component.
        let dir = plugin(&[("hooks.json", "{}")]);
        let layout = PluginLayout::read(dir.path());
        assert_eq!(
            codes(&layout),
            [("hooks.json", H012), (".claude-plugin/plugin.json", P001)]
        );
        // The manifest is optional.
        for file in [
            "agents/a.md",
            "skills/s/SKILL.md",
            ".mcp.json",
            "hooks/hooks.json",
        ] {
            let dir = plugin(&[(file, "")]);
            assert!(PluginLayout::read(dir.path()).faults.is_empty(), "{file}");
        }
    }

    #[test]
    fn roots() {
        let dir = plugin(&[(".claude-plugin/plugin.json", "{}")]);
        let manifest_dir = dir.path().join(MANIFEST_DIR);
        assert_eq!(plugin_root(&manifest_dir), dir.path());
        assert_eq!(plugin_root(dir.path()), dir.path());
        assert_eq!(plugin_root(Path::new(".claude-plugin/")), Path::new("."));
        assert_eq!(
            root_of_manifest(&manifest_dir.join("plugin.json")),
            dir.path()
        );
        assert_eq!(
            root_of_manifest(&dir.path().join("plugin.json")),
            dir.path()
        );
        assert_eq!(root_of_manifest(Path::new("plugin.json")), Path::new("."));
    }

    #[test]
    fn path_rules() {
        for (name, path) in [
            ("commands", "./a"),
            ("commands", "./a/b.md"),
            ("agents", "./a/b.md"),
            ("skills", "./a/"),
            ("skills", "."),
            ("skills", "./"),
            ("hooks", "./a/c.json"),
            ("mcpServers", "https://example.com/s.mcpb"),
        ] {
            assert_eq!(check(name, path), None, "{name} {path}");
        }
        for (name, path, code) in [
            ("commands", "/a", P006),
            ("commands", "./../a", P011),
            ("commands", "./a/../a", P011),
            ("commands", r"./a\..\a", P011),
            ("commands", "a", P013),
            ("commands", "", P013),
            ("commands", ".", P013),
            ("commands", r"./a\b.md", P013),
            ("agents", "./a", P013),
            ("agents", "./none.md", P007),
            ("skills", "./a/b.md", P013),
            ("hooks", "./a/b.md", P013),
            ("themes", "./none", P007),
        ] {
            assert_eq!(check(name, path), Some(code), "{name} {path}");
        }
    }

    #[test]
    fn definitions_in_the_manifest() {
        let invalid = |json: &str| {
            let manifest: Value = serde_json::from_str(json).unwrap();
            let entries = FIELDS.iter().flat_map(|field| entries(&manifest, field));
            entries
                .filter(|entry| matches!(entry, Entry::Invalid))
                .count()
        };
        for json in [
            r#"{ "mcpServers": { "s": {} }, "lspServers": ["./l.json", {}] }"#,
            r#"{ "experimental": { "monitors": [{}], "themes": ["./t"], "evals": 3 } }"#,
            r#"{ "commands": { "a": { "content": "Hi" } } }"#,
        ] {
            assert_eq!(invalid(json), 0, "{json}");
        }
        for json in [
            r#"{ "agents": { "a": {} } }"#,
            r#"{ "skills": 3 }"#,
            r#"{ "commands": { "a": {} } }"#,
            r#"{ "commands": { "a": { "content": "Hi", "source": "./a.md" } } }"#,
        ] {
            assert_eq!(invalid(json), 1, "{json}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_that_lead_outside_are_not_read() {
        use std::os::unix::fs::symlink;

        let outside = plugin(&[
            ("plugin.json", r#"{ "hooks": "./h.json" }"#),
            ("h.json", "{}"),
            ("a.md", ""),
            ("s/SKILL.md", ""),
        ]);
        let target = |path: &str| outside.path().join(path);

        let dir = plugin(&[
            (
                ".claude-plugin/plugin.json",
                r#"{ "hooks": "./h.json", "skills": "./s" }"#,
            ),
            ("agents/real.md", ""),
            ("commands/real/c.md", ""),
        ]);
        let link = |from: &str, to: &str| symlink(target(from), dir.path().join(to)).unwrap();
        link("h.json", "h.json");
        link("s", "s");
        link("a.md", "agents/a.md");
        link("", "commands/out");
        fs::create_dir(dir.path().join("hooks")).unwrap();
        link("h.json", "hooks/hooks.json");
        // A link inside the plugin is followed.
        symlink("real.md", dir.path().join("agents/same.md")).unwrap();
        symlink("real/c.md", dir.path().join("commands/link.md")).unwrap();

        let layout = PluginLayout::read(dir.path());
        assert!(layout.hooks.is_empty());
        assert!(layout.skills.is_empty());
        assert_eq!(labels(&layout.agents), ["agents/real.md"]);
        assert_eq!(labels(&layout.commands), ["commands/link.md"]);
        assert_eq!(
            codes(&layout),
            [
                ("hooks/hooks.json", P011),
                ("agents/a.md", P011),
                ("commands/out", P011),
            ]
        );
        let diags = crate::validate_manifest(&dir.path().join(".claude-plugin/plugin.json"));
        let links = diags.iter().filter(|d| d.code == P011);
        assert!(links.clone().all(Diagnostic::is_warning));
        assert_eq!(links.count(), 2);

        // The manifest itself, and whole default folders.
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join(MANIFEST_DIR)).unwrap();
        for (from, to) in [
            ("plugin.json", ".claude-plugin/plugin.json"),
            ("", "agents"),
            ("", "skills"),
        ] {
            symlink(target(from), dir.path().join(to)).unwrap();
        }
        let layout = PluginLayout::read(dir.path());
        assert!(layout.manifest.is_none());
        assert!(read_manifest(dir.path()).is_none());
        assert!(layout.agents.is_empty() && layout.skills.is_empty());
        assert_eq!(
            codes(&layout),
            [
                (".claude-plugin/plugin.json", P011),
                ("agents", P011),
                ("skills", P011),
            ]
        );
        assert!(crate::validate_cross_component(dir.path()).is_empty());
    }
}
