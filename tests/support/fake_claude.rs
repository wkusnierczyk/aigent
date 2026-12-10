//! A stand-in for the `claude` CLI that calls no model. `tests/claude_engine.rs` compiles it with
//! `rustc` (std only) and puts it on `PATH` under the name `claude`.
//!
//! It replays the streams of `tests/fixtures/streams/`. What it does is in the words of the query:
//!
//! - `stream=a,b,c`: replay `a` the first time this query is asked, then `b`, then `c`, and so on.
//!   Besides the recordings there are `hang` (start and never answer), `early` (start and exit),
//!   `none` (print nothing) and `login` (the CLI's answer when nobody is logged in).
//! - `delay=<ms>`: wait before each line.
//! - `exit=<code>`, `stderr=<word>`: exit code and text on standard error.
//! - `noise`: first fill standard error with more than a pipe holds.
//! - `child`: start a process that does not end by itself and holds the output open. It writes to
//!   the file `heartbeat` all the time.
//! - `cost=<usd>`: the last event gives this as the cost of the trial, as the CLI does. The
//!   recordings do not keep it.
//! - `allowed`: let the tools run. The recordings were made without the settings that deny them, so
//!   otherwise their results are replaced by a denial.
//! - `plugin`, `rival`, `unloaded`: the skill is also loaded from a plugin, the copy of another run
//!   is loaded too, or the skill is not loaded at all.
//!
//! Its directory holds its files: `streams` (the path of the recordings) and `version` for input,
//! and a `call-<pid>` for every query it was asked.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const RECORDED_SKILL: &str = "trip-planner-1a2b3c4d";

fn main() {
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap().to_path_buf();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args[0].as_str() {
        "--version" => {
            let version = fs::read_to_string(dir.join("version"));
            println!("{}", version.unwrap_or("2.1.332 (Claude Code)".into()));
        }
        "--heartbeat" => {
            // Not for ever, in case a test fails to end it.
            for _ in 0..1500 {
                let mut file = fs::OpenOptions::new();
                let mut file = file.create(true).append(true).open(&args[1]).unwrap();
                file.write_all(b".").unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        _ => answer(&exe, &dir, &args),
    }
}

fn answer(exe: &Path, dir: &Path, args: &[String]) {
    let query = args.last().unwrap();
    let words: Vec<&str> = query.split_whitespace().collect();
    let has = |word: &str| words.contains(&word);
    let value = |key: &str| words.iter().find_map(|w| w.strip_prefix(key));

    let skills = PathBuf::from(".claude/skills");
    // In a project there may be others, and copies that an earlier run has left.
    let newest = fs::read_dir(&skills)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name().to_str().unwrap().starts_with("trip-planner-"))
        .max_by_key(|entry| entry.metadata().unwrap().modified().unwrap());
    let skill = newest.unwrap().file_name().into_string().unwrap();
    log_call(dir, args, &skills.join(&skill));

    if has("noise") {
        std::io::stderr().write_all(&[b'x'; 300_000]).unwrap();
    }
    if has("child") {
        let heartbeat = dir.join("heartbeat");
        let _ = Command::new(exe).arg("--heartbeat").arg(&heartbeat).spawn().unwrap();
        while !heartbeat.exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    let streams: Vec<&str> = value("stream=").unwrap_or("text-only").split(',').collect();
    let stream = streams[turn(dir, query) % streams.len()];
    let recorded = |name: &str| {
        let recordings = fs::read_to_string(dir.join("streams")).unwrap();
        let path = PathBuf::from(recordings).join(format!("{name}.jsonl"));
        fs::read_to_string(path).unwrap().replace(RECORDED_SKILL, &skill)
    };
    let mut lines: Vec<String> = match stream {
        "none" => vec![],
        "hang" | "early" => recorded("skill").lines().take(1).map(str::to_string).collect(),
        "login" => vec![
            recorded("skill").lines().next().unwrap().to_string(),
            r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#.to_string(),
        ],
        name => recorded(name).lines().map(str::to_string).collect(),
    };
    if let Some(init) = lines.first_mut() {
        let own = if has("unloaded") { "pdf" } else { &skill };
        let original = skill.rsplit_once('-').unwrap().0;
        let mut rival = String::new();
        if has("plugin") {
            rival = format!(",\"tools:{original}\"");
        }
        if has("rival") {
            rival = format!(",\"{original}-0000000a\"");
        }
        *init = init.replacen('{', &format!("{{\"skills\":[\"{own}\"{rival}],"), 1);
    }
    if let (Some(cost), Some(result)) = (value("cost="), lines.last_mut()) {
        if result.starts_with("{\"type\":\"result\"") {
            *result = result.replacen('{', &format!("{{\"total_cost_usd\":{cost},"), 1);
        }
    }
    if !has("allowed") {
        for line in lines.iter_mut().filter(|line| line.contains("\"tool_result\"")) {
            *line = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"PreToolUse:Bash hook error: [exit 2]: No stderr output","is_error":true,"tool_use_id":"t"}]},"parent_tool_use_id":null}"#.to_string();
        }
    }
    for line in lines {
        if let Some(ms) = value("delay=") {
            std::thread::sleep(Duration::from_millis(ms.parse().unwrap()));
        }
        // The runner may have closed the pipe.
        if writeln!(std::io::stdout(), "{line}").is_err() {
            return;
        }
    }
    if stream == "hang" {
        std::thread::sleep(Duration::from_secs(30));
    }
    if let Some(text) = value("stderr=") {
        eprintln!("{text}");
    }
    std::process::exit(value("exit=").map_or(0, |code| code.parse().unwrap()));
}

/// How many times the query was asked before.
fn turn(dir: &Path, query: &str) -> usize {
    let id: u64 = query.bytes().fold(7, |id: u64, b| id.wrapping_mul(31).wrapping_add(b.into()));
    let taken = |n: &usize| {
        let file = dir.join(format!("turn-{id:x}-{n}"));
        fs::OpenOptions::new().write(true).create_new(true).open(file).is_err()
    };
    (0..).take_while(taken).count()
}

/// Writes down what the runner gave: arguments, directory, environment, input, settings and skill.
fn log_call(dir: &Path, args: &[String], skill: &Path) {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    let settings = args.iter().position(|arg| arg == "--settings").unwrap() + 1;
    let mut files: Vec<String> = fs::read_dir(skill)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    let log = format!(
        "args: {args:?}\ncwd: {}\nCLAUDECODE: {:?}\ninput: {}\nsettings: {}\nfiles: {files:?}\n\
         gitignore: {}\n{}",
        std::env::current_dir().unwrap().display(),
        std::env::var_os("CLAUDECODE"),
        input.len(),
        fs::read_to_string(&args[settings]).unwrap(),
        fs::read_to_string(skill.join(".gitignore")).unwrap_or_default().trim(),
        fs::read_to_string(skill.join("SKILL.md")).unwrap(),
    );
    fs::write(dir.join(format!("call-{}", std::process::id())), log).unwrap();
}
