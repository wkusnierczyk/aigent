use std::io::IsTerminal;
use std::path::{Path, PathBuf};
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

/// How often a watched path is looked at, to see whether it has gone or come back. The
/// watcher loses a folder that is deleted, also when one of the same name replaces it.
const LOOK: Duration = Duration::from_secs(1);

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
/// be watched at the start ends the program with status 1. One that is deleted later is
/// reported by the next pass, as `validate` reports it, and watched again when it is back.
pub(crate) fn run_watch_mode(skill_dirs: &[PathBuf], pass: &Pass) -> ! {
    if matches!(pass.format, super::Format::Json) {
        super::engine::usage_error(
            "--watch prints a new report after each change, which is not one JSON document: \
             it cannot be used with --format json",
        );
    }

    let (tx, rx) = mpsc::channel::<Signal>();
    let watcher = RecommendedWatcher::new(tx, Config::default()).unwrap_or_else(|e| {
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
    let mut roots = Roots {
        watcher,
        roots: watch_paths.into_iter().map(Root::new).collect(),
    };
    if !roots.watch_all() {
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
        let mut check = |signal: Option<&Signal>| match signal {
            Some(signal) => {
                roots.note(signal);
                is_change(signal)
            }
            None => roots.look(),
        };
        if !wait_for_change(&rx, &mut check) {
            eprintln!("aigent validate: the file watcher has stopped");
            std::process::exit(1);
        }
        // A path that came back during the wait is watched before it is read.
        roots.look();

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

/// What tells a folder from another one of the same name that has replaced it: the device
/// and the file number.
#[cfg(unix)]
type Identity = (u64, u64);

/// What tells a folder from another one of the same name that has replaced it: the time it
/// was made.
#[cfg(not(unix))]
type Identity = std::time::SystemTime;

/// The identity of the folder at a path, if there is one.
#[cfg(unix)]
fn identity(path: &Path) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// The identity of the folder at a path, if there is one.
#[cfg(not(unix))]
fn identity(path: &Path) -> Option<Identity> {
    std::fs::metadata(path).ok().and_then(|m| m.created().ok())
}

/// A path that is watched, and what is known about the watch on it.
struct Root {
    /// The path as it was given.
    path: PathBuf,
    /// The path as events may name it.
    resolved: Option<PathBuf>,
    /// The folder the watch was put on.
    identity: Option<Identity>,
    /// Whether the watch is in place.
    watched: bool,
    /// Whether a failure to watch it again has been reported since it was lost.
    reported: bool,
}

impl Root {
    fn new(path: PathBuf) -> Self {
        Root {
            path,
            resolved: None,
            identity: None,
            watched: false,
            reported: false,
        }
    }

    /// Whether an event names this path itself.
    fn is(&self, path: &Path) -> bool {
        path == self.path || self.resolved.as_deref() == Some(path)
    }
}

/// The watcher and the paths it watches.
struct Roots {
    watcher: RecommendedWatcher,
    roots: Vec<Root>,
}

impl Roots {
    /// Puts a watch on the path of a root, with everything below it.
    fn watch(watcher: &mut RecommendedWatcher, root: &mut Root) -> notify::Result<()> {
        watcher.watch(&root.path, RecursiveMode::Recursive)?;
        root.resolved = std::fs::canonicalize(&root.path).ok();
        root.identity = identity(&root.path);
        root.watched = true;
        root.reported = false;
        Ok(())
    }

    /// Watches every root, for the start. Reports each that cannot be watched, and returns
    /// whether all can.
    fn watch_all(&mut self) -> bool {
        let mut all = true;
        for root in &mut self.roots {
            if let Err(e) = Self::watch(&mut self.watcher, root) {
                eprintln!(
                    "aigent validate: cannot watch {}: {e}",
                    super::shown(&root.path),
                    e = super::line(&e)
                );
                all = false;
            }
        }
        all
    }

    /// Takes note of an event that says a root itself was removed or renamed: its watch is
    /// gone, even if the path exists again by the time anyone looks.
    fn note(&mut self, signal: &Signal) {
        let Ok(event) = signal else { return };
        if !matches!(
            event.kind,
            EventKind::Remove(_) | EventKind::Modify(notify::event::ModifyKind::Name(_))
        ) {
            return;
        }
        for root in &mut self.roots {
            if root.watched && event.paths.iter().any(|path| root.is(path)) {
                let _ = self.watcher.unwatch(&root.path);
                root.watched = false;
            }
        }
    }

    /// Looks at every root: one that is gone or was replaced loses its watch, and one that
    /// is there without a watch gets one. Returns whether a root was lost or got its watch
    /// back, which calls for a pass: the pass reports a missing path as `validate` does,
    /// and shows what is in one that has come back.
    fn look(&mut self) -> bool {
        let mut changed = false;
        for root in &mut self.roots {
            let found = identity(&root.path);
            if root.watched && (found.is_none() || found != root.identity) {
                let _ = self.watcher.unwatch(&root.path);
                root.watched = false;
                changed = true;
            }
            if !root.watched && root.path.exists() {
                match Self::watch(&mut self.watcher, root) {
                    Ok(()) => changed = true,
                    Err(e) if !root.reported => {
                        eprintln!(
                            "warning: cannot watch {} again yet: {e}",
                            super::shown(&root.path),
                            e = super::line(&e)
                        );
                        root.reported = true;
                    }
                    Err(_) => {}
                }
            }
        }
        changed
    }
}

/// Blocks until something has changed and the changes have stopped for [`QUIET`] (or have
/// gone on for [`LONGEST_WAIT`]). Changes that arrived while the last pass ran count too:
/// they are still in the channel. Returns false when the watcher is gone.
///
/// `check` is called with each signal of the watcher and says whether it is a change. It is
/// also called with nothing every [`LOOK`] while there is no change, to look at the watched
/// paths themselves, and says whether that calls for a pass.
fn wait_for_change(rx: &Receiver<Signal>, check: &mut dyn FnMut(Option<&Signal>) -> bool) -> bool {
    loop {
        match rx.recv_timeout(LOOK) {
            Ok(signal) if check(Some(&signal)) => break,
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) if check(None) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
    let deadline = Instant::now() + LONGEST_WAIT;
    let mut quiet_until = Instant::now() + QUIET;
    loop {
        let wait = quiet_until
            .min(deadline)
            .saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(signal) if check(Some(&signal)) => quiet_until = Instant::now() + QUIET,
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

    fn wait(rx: &Receiver<Signal>) -> bool {
        wait_for_change(rx, &mut |signal| signal.is_some_and(is_change))
    }

    #[test]
    fn a_look_at_the_paths_can_end_the_wait() {
        let (_tx, rx) = mpsc::channel::<Signal>();
        let mut looks = 0;
        let start = Instant::now();
        assert!(wait_for_change(&rx, &mut |signal| {
            assert!(signal.is_none());
            looks += 1;
            looks == 2
        }));
        assert!(start.elapsed() >= LOOK * 2);
    }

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
        assert!(wait(&rx));
        // Three gaps of 50 ms, then the quiet time after the last event.
        assert!(start.elapsed() >= Duration::from_millis(150) + QUIET);
        let tx = sender.join().unwrap();
        assert!(rx.try_recv().is_err(), "the burst is used up");
        drop(tx);
        assert!(!wait(&rx), "a closed channel ends the wait");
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
        assert!(wait(&rx));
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
        assert!(wait(&rx));
        assert!(start.elapsed() >= LONGEST_WAIT);
        assert!(start.elapsed() < LONGEST_WAIT + Duration::from_secs(2));
        drop(rx);
        sender.join().unwrap();
    }
}
