use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::validate::Pass;

/// How long the watched folders must be quiet before a pass runs. A save is often several
/// events (truncate and write, or write to a temporary file and rename): the pass waits for
/// the last one, so it never shows a half-written file.
const QUIET: Duration = Duration::from_millis(300);

/// The longest a pass waits for quiet after the first change, so that a folder that keeps
/// changing still gets a result.
const LONGEST_WAIT: Duration = Duration::from_secs(2);

/// Environment variable that ends watch mode after the given number of passes (the first
/// one counts), with the exit status of the last pass. It exists for tests and scripts;
/// without it watch mode runs until it is interrupted.
const MAX_RUNS: &str = "AIGENT_WATCH_MAX_RUNS";

/// What comes out of the file watcher: a change, or an error of the watcher.
type Signal = notify::Result<Event>;

/// Run watch mode: validate, then validate again after each change under the given paths.
///
/// The paths are watched as they were given (a `SKILL.md` file as its folder), with
/// everything below them, so a skill that is added later is noticed. A path that cannot
/// be watched ends the program with status 1.
pub(crate) fn run_watch_mode(skill_dirs: &[PathBuf], pass: &Pass) -> ! {
    if matches!(pass.format, super::Format::Json) {
        super::engine::usage_error(
            "--watch prints a new report after each change, which is not one JSON document: \
             it cannot be used with --format json",
        );
    }

    let (tx, rx) = mpsc::channel::<Signal>();
    let mut watcher = RecommendedWatcher::new(tx, Config::default()).unwrap_or_else(|e| {
        eprintln!(
            "aigent validate: cannot start the file watcher: {e}",
            e = super::line(&e)
        );
        std::process::exit(1);
    });

    // Watch before the first pass, so that a change made during it is not missed.
    let mut watch_paths: Vec<PathBuf> = Vec::new();
    for path in skill_dirs {
        let path = super::resolve_skill_dir(path);
        if !watch_paths.contains(&path) {
            watch_paths.push(path);
        }
    }
    if watch_paths.is_empty() {
        eprintln!("Usage: aigent validate --watch <skill-dir> [<skill-dir>...]");
        std::process::exit(1);
    }
    let mut unwatched = false;
    for path in &watch_paths {
        if let Err(e) = watcher.watch(path, RecursiveMode::Recursive) {
            eprintln!(
                "aigent validate: cannot watch {}: {e}",
                super::shown(path),
                e = super::line(&e)
            );
            unwatched = true;
        }
    }
    if unwatched {
        std::process::exit(1);
    }

    let max_runs = max_runs();
    let mut runs: u64 = 0;
    loop {
        let failed = pass.run(skill_dirs);
        runs += 1;
        if max_runs.is_some_and(|max| runs >= max) {
            std::process::exit(i32::from(failed));
        }

        eprintln!("Watching for changes... (press Ctrl+C to stop)");
        if !wait_for_change(&rx) {
            eprintln!("aigent validate: the file watcher has stopped");
            std::process::exit(1);
        }

        // A fresh screen for each report, when there is a screen.
        if std::io::stderr().is_terminal() {
            eprint!("\x1b[2J\x1b[H");
        }
    }
}

/// The number of passes after which watch mode ends, if `AIGENT_WATCH_MAX_RUNS` gives one.
fn max_runs() -> Option<u64> {
    std::env::var(MAX_RUNS)
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|n| *n > 0)
}

/// Blocks until something has changed and the changes have stopped for [`QUIET`] (or have
/// gone on for [`LONGEST_WAIT`]). Changes that arrived while the last pass ran count too:
/// they are still in the channel. Returns false when the watcher is gone.
fn wait_for_change(rx: &Receiver<Signal>) -> bool {
    loop {
        match rx.recv() {
            Ok(signal) if is_change(&signal) => break,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    let deadline = Instant::now() + LONGEST_WAIT;
    let mut quiet_until = Instant::now() + QUIET;
    loop {
        let wait = quiet_until
            .min(deadline)
            .saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(signal) if is_change(&signal) => quiet_until = Instant::now() + QUIET,
            Ok(_) => {}
            // The changes seen so far still deserve their pass.
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return true,
        }
        if Instant::now() >= deadline {
            return true;
        }
    }
}

/// Whether a signal of the watcher calls for a new pass. Reading a file is not a change:
/// some systems report it, and the pass reads the files it watches, so counting it would
/// make each pass start the next. An error of the watcher is shown and counts as a change,
/// because it can mean that events were lost.
fn is_change(signal: &Signal) -> bool {
    match signal {
        Ok(event) => !matches!(event.kind, EventKind::Access(_)),
        Err(e) => {
            eprintln!("warning: file watcher: {e}", e = super::line(e));
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};

    fn change() -> Signal {
        Ok(Event::new(EventKind::Modify(ModifyKind::Any)))
    }

    #[test]
    fn reading_a_file_is_not_a_change() {
        for kind in [
            AccessKind::Any,
            AccessKind::Read,
            AccessKind::Open(AccessMode::Any),
            AccessKind::Close(AccessMode::Read),
        ] {
            assert!(!is_change(&Ok(Event::new(EventKind::Access(kind)))));
        }
    }

    #[test]
    fn writes_and_watcher_errors_are_changes() {
        for kind in [
            EventKind::Any,
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Any),
            EventKind::Remove(RemoveKind::Folder),
        ] {
            assert!(is_change(&Ok(Event::new(kind))));
        }
        assert!(is_change(&Err(notify::Error::generic("lost events"))));
    }

    #[test]
    fn a_burst_is_one_change_and_waits_for_quiet() {
        let (tx, rx) = mpsc::channel::<Signal>();
        let sender = std::thread::spawn(move || {
            for _ in 0..4 {
                tx.send(change()).unwrap();
                std::thread::sleep(Duration::from_millis(50));
            }
            tx
        });
        let start = Instant::now();
        assert!(wait_for_change(&rx));
        // Three gaps of 50 ms, then the quiet time after the last event.
        assert!(start.elapsed() >= Duration::from_millis(150) + QUIET);
        let tx = sender.join().unwrap();
        assert!(rx.try_recv().is_err(), "the burst is used up");
        drop(tx);
        assert!(!wait_for_change(&rx), "a closed channel ends the wait");
    }

    #[test]
    fn reads_do_not_start_or_prolong_the_wait() {
        let (tx, rx) = mpsc::channel::<Signal>();
        let read = || Ok(Event::new(EventKind::Access(AccessKind::Read)));
        tx.send(read()).unwrap();
        tx.send(change()).unwrap();
        let sender = std::thread::spawn(move || {
            while tx.send(read()).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let start = Instant::now();
        assert!(wait_for_change(&rx));
        assert!(start.elapsed() < LONGEST_WAIT - Duration::from_millis(500));
        drop(rx);
        sender.join().unwrap();
    }

    #[test]
    fn a_folder_that_never_rests_still_gets_a_pass() {
        let (tx, rx) = mpsc::channel::<Signal>();
        let sender = std::thread::spawn(move || {
            while tx.send(change()).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let start = Instant::now();
        assert!(wait_for_change(&rx));
        assert!(start.elapsed() >= LONGEST_WAIT);
        assert!(start.elapsed() < LONGEST_WAIT + Duration::from_secs(2));
        drop(rx);
        sender.join().unwrap();
    }
}
