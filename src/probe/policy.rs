//! Looks for Claude Code settings that interfere with the hook that denies every tool call.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::install::probe_error;
use crate::errors::Result;
use crate::parser::read_file_checked;

/// The directory of the user's Claude Code settings.
pub(super) fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) if !dir.is_empty() => Some(dir.into()),
        _ => std::env::home_dir().map(|home| home.join(".claude")),
    }
}

/// Checks that no managed settings on this machine keep the hook from running.
///
/// Managed settings have precedence over the settings of the trials. They may say that only the
/// hooks of the organization run, or none. Which of several sources `claude` uses is not looked at:
/// one that says so is enough to refuse. A source that cannot be read is refused too.
///
/// Settings that `claude` fetches from a server are known only once it has stored them. If they come
/// with the first trial, the result of the tool that then ran stops the run.
///
/// # Errors
///
/// Returns an error that names the source and the setting.
pub(super) fn check_managed_settings() -> Result<()> {
    let directory = if cfg!(windows) {
        r"C:\Program Files\ClaudeCode"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    };
    let mut files = files_in(Path::new(directory))?;
    // What came from a server the last time
    files.extend(config_dir().map(|dir| dir.join("remote-settings.json")));
    for file in files {
        // Not `exists`, which is also false for a file that cannot be looked at.
        if matches!(file.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            continue;
        }
        check(&read_file_checked(&file)?, &file.display().to_string())?;
    }
    for (source, output) in device_policies()? {
        check(&output, &source)?;
    }
    Ok(())
}

/// The managed settings files of a directory.
fn files_in(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut files = vec![directory.join("managed-settings.json")];
    let drop_ins = directory.join("managed-settings.d");
    match std::fs::read_dir(&drop_ins) {
        Ok(entries) => {
            for entry in entries {
                let file = entry?.path();
                if file
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    files.push(file);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            let drop_ins = drop_ins.display();
            return Err(probe_error(format!("cannot read {drop_ins}: {e}")));
        }
    }
    Ok(files)
}

/// The policies that a device management system has set, as JSON, each with a name for its source.
#[cfg(target_os = "macos")]
fn device_policies() -> Result<Vec<(String, String)>> {
    const DOMAIN: &str = "com.anthropic.claudecode.plist";
    let preferences = Path::new("/Library/Managed Preferences");
    let mut files = vec![preferences.join(DOMAIN)];
    if let Some(user) = std::env::var_os("USER") {
        files.push(preferences.join(user).join(DOMAIN));
    }
    let mut policies = Vec::new();
    for file in files.iter().filter(|file| file.exists()) {
        let output = std::process::Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-", "--"])
            .arg(file)
            .output()?;
        let source = file.display().to_string();
        policies.push((source, String::from_utf8_lossy(&output.stdout).into_owned()));
    }
    Ok(policies)
}

/// The policies that a device management system has set, as JSON, each with a name for its source.
#[cfg(windows)]
fn device_policies() -> Result<Vec<(String, String)>> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut policies = Vec::new();
    for hive in ["HKLM", "HKCU"] {
        let key = format!(r"{hive}\SOFTWARE\Policies\ClaudeCode");
        let output = std::process::Command::new(Path::new(&root).join(r"System32\reg.exe"))
            .args(["query", &key, "/v", "Settings"])
            .output()?;
        // It fails if there is no such value.
        if output.status.success() {
            policies.push((
                key,
                registry_value(&String::from_utf8_lossy(&output.stdout)).to_string(),
            ));
        }
    }
    Ok(policies)
}

/// The policies that a device management system has set. There is no such system here.
#[cfg(not(any(target_os = "macos", windows)))]
fn device_policies() -> Result<Vec<(String, String)>> {
    Ok(Vec::new())
}

/// The JSON object in the output of `reg query`, which has the name and the type before it.
#[cfg(any(windows, test))]
fn registry_value(output: &str) -> &str {
    match (output.find('{'), output.rfind('}')) {
        (Some(start), Some(end)) if start < end => &output[start..=end],
        _ => output,
    }
}

/// Checks the content of one source of managed settings.
fn check(content: &str, source: &str) -> Result<()> {
    let refuse = |reason: &str| {
        Err(probe_error(format!(
            "cannot keep tools from running: {reason} in the managed settings of Claude Code \
             ({source})"
        )))
    };
    let Ok(Value::Object(settings)) = serde_json::from_str(content) else {
        return refuse("there is something that is not a JSON object");
    };
    // `claude` takes an invalid value of this one for the strict one.
    if !matches!(
        settings.get("allowManagedHooksOnly"),
        None | Some(Value::Null | Value::Bool(false))
    ) {
        return refuse("allowManagedHooksOnly is set");
    }
    if settings.get("disableAllHooks") == Some(&Value::Bool(true)) {
        return refuse("disableAllHooks is set");
    }
    if settings.contains_key("policyHelper") {
        return refuse("a policyHelper, whose settings aigent does not know, is set");
    }
    Ok(())
}

/// A warning if hooks are turned off in these settings files, the first of which has precedence. The trials have to turn them on.
pub(super) fn hooks_warning(files: &[PathBuf]) -> Option<String> {
    let (file, off) = files.iter().find_map(|file| {
        let settings: Value = serde_json::from_str(&read_file_checked(file).ok()?).ok()?;
        Some((file, settings.get("disableAllHooks")?.as_bool()?))
    })?;
    off.then(|| {
        format!(
            "disableAllHooks in {} has no effect during the trials: your hooks run, because \
             aigent needs a hook to deny tool calls",
            file.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_turn_the_hook_off_are_refused() {
        for (content, reason) in [
            (
                r#"{"allowManagedHooksOnly": true}"#,
                "allowManagedHooksOnly",
            ),
            (
                r#"{"allowManagedHooksOnly": "true"}"#,
                "allowManagedHooksOnly",
            ),
            (r#"{"disableAllHooks": true}"#, "disableAllHooks"),
            (r#"{"policyHelper": {"path": "/x"}}"#, "policyHelper"),
            ("", "not a JSON object"),
            ("[]", "not a JSON object"),
        ] {
            let error = check(content, "some file").unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
            assert!(error.contains("(some file)"), "{error}");
        }
        for content in [
            "{}",
            r#"{"allowManagedHooksOnly": false, "disableAllHooks": false, "hooks": {}}"#,
            // `claude` drops an invalid value of this one.
            r#"{"disableAllHooks": "true"}"#,
        ] {
            assert!(check(content, "").is_ok(), "{content}");
        }
    }

    #[test]
    fn the_files_are_the_main_one_and_the_drop_ins() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("managed-settings.json");
        assert_eq!(files_in(dir.path()).unwrap(), [main.as_path()]);
        let drop_ins = dir.path().join("managed-settings.d");
        std::fs::create_dir(&drop_ins).unwrap();
        for name in ["10-a.json", "notes.txt"] {
            std::fs::write(drop_ins.join(name), "{}").unwrap();
        }
        assert_eq!(
            files_in(dir.path()).unwrap(),
            [main, drop_ins.join("10-a.json")]
        );
    }

    #[test]
    fn the_first_file_with_the_setting_decides_about_the_warning() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, content: &str| {
            let file = dir.path().join(name);
            std::fs::write(&file, content).unwrap();
            file
        };
        let on = file("on.json", r#"{"disableAllHooks": false}"#);
        let off = file("off.json", r#"{"disableAllHooks": true}"#);
        let other = file("other.json", "{}");
        let missing = dir.path().join("missing.json");
        let warning = hooks_warning(&[missing.clone(), other.clone(), off.clone()]).unwrap();
        assert!(warning.contains("off.json"), "{warning}");
        assert_eq!(hooks_warning(&[on, off]), None);
        assert_eq!(hooks_warning(&[missing, other]), None);
    }

    #[test]
    fn the_registry_value_is_found_in_the_output_of_reg() {
        let output = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\ClaudeCode\r\n    Settings    \
                      REG_SZ    {\"allowManagedHooksOnly\": true}\r\n\r\n";
        assert_eq!(registry_value(output), r#"{"allowManagedHooksOnly": true}"#);
        assert_eq!(registry_value("nothing"), "nothing");
    }
}
