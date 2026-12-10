//! Runs a command, reads its output a line at a time, and ends it with everything it started.
//!
//! Std can end only the process it spawned. To end its children too, the command gets its own
//! process group on Unix and its own job object on Windows. This file holds the system calls for
//! that, and for noticing Ctrl-C: a process group of its own also means that Ctrl-C in the terminal
//! no longer reaches the command, so aigent has to pass it on.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often a quiet command is checked for a cancellation and for its exit.
const TICK: Duration = Duration::from_millis(50);
/// How long to wait for output after the command has exited. Its pipes normally close at once.
const GRACE: Duration = Duration::from_secs(2);
/// How much of the end of the standard error is kept.
const STDERR_TAIL: usize = 4096;

/// How a command ended.
#[derive(Debug)]
pub(crate) enum End {
    /// `on_line` has seen enough.
    Stopped,
    /// The output ended.
    Closed {
        /// The exit status, if the command exited by itself.
        status: Option<ExitStatus>,
        /// The end of the standard error.
        stderr: String,
    },
    /// The time limit passed.
    TimedOut,
    /// `cancelled` returned true.
    Cancelled,
}

/// Runs a command with its standard input closed and passes each line of its output to `on_line`
/// until that returns true. However it ends, every process it started is gone afterwards, except
/// those that left its process group (Unix).
///
/// # Errors
///
/// Returns an error if the command cannot be started.
pub(crate) fn run(
    command: &mut Command,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
    mut on_line: impl FnMut(&[u8]) -> bool,
) -> std::io::Result<End> {
    let deadline = Instant::now() + timeout;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree = Tree::spawn(command)?;
    let lines = read_lines(tree.child.stdout.take());
    let stderr = Tail::read(tree.child.stderr.take());

    let mut exited: Option<(ExitStatus, Instant)> = None;
    loop {
        if cancelled() {
            return Ok(End::Cancelled);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(End::TimedOut);
        }
        match lines.recv_timeout(left.min(TICK)) {
            Ok(line) => {
                if on_line(&line) {
                    return Ok(End::Stopped);
                }
            }
            Err(RecvTimeoutError::Timeout) => match exited {
                Some((_, at)) if at.elapsed() > GRACE => break,
                Some(_) => {}
                None => exited = tree.exit_status().map(|status| (status, Instant::now())),
            },
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // The output closes just before the command exits.
    let status = match exited {
        Some((status, _)) => Some(status),
        None => wait_until(|| tree.exit_status()),
    };
    tree.kill();
    Ok(End::Closed {
        status,
        stderr: stderr.finish(),
    })
}

/// Polls for up to [`GRACE`].
fn wait_until<T>(mut poll: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        let value = poll();
        if value.is_some() || start.elapsed() > GRACE {
            return value;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Reads lines on a thread of their own. The thread ends with the pipe, or when the receiver is
/// dropped and the next line comes. It is not joined, so nothing can keep it from going away.
fn read_lines(stdout: Option<ChildStdout>) -> Receiver<Vec<u8>> {
    let (sender, receiver) = sync_channel(64);
    if let Some(stdout) = stdout {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match reader.read_until(b'\n', &mut line) {
                    Ok(1..) if sender.send(line).is_ok() => {}
                    _ => break,
                }
            }
        });
    }
    receiver
}

/// Reads the standard error to its end, so that the command never waits for a full pipe, and keeps
/// the last part.
struct Tail {
    kept: Arc<Mutex<Vec<u8>>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Tail {
    fn read(stderr: Option<ChildStderr>) -> Self {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&kept);
        let reader = stderr.map(|mut stderr| {
            std::thread::spawn(move || {
                let mut buffer = [0; STDERR_TAIL];
                while let Ok(n @ 1..) = stderr.read(&mut buffer) {
                    let mut kept = shared.lock().unwrap_or_else(PoisonError::into_inner);
                    kept.extend_from_slice(&buffer[..n]);
                    let excess = kept.len().saturating_sub(STDERR_TAIL);
                    kept.drain(..excess);
                }
            })
        });
        Self { kept, reader }
    }

    fn finish(self) -> String {
        if let Some(reader) = &self.reader {
            wait_until(|| reader.is_finished().then_some(()));
        }
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&kept).trim().to_string()
    }
}

/// A process and everything it starts. Dropping it ends them all.
struct Tree {
    child: Child,
    group: Group,
    ended: bool,
}

impl Tree {
    fn spawn(command: &mut Command) -> std::io::Result<Self> {
        Group::prepare(command);
        let mut child = command.spawn()?;
        match Group::of(&child) {
            Ok(group) => Ok(Self {
                child,
                group,
                ended: false,
            }),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }

    /// The exit status if the process has exited. Then the processes it left behind are ended, so
    /// that its pipes close.
    fn exit_status(&mut self) -> Option<ExitStatus> {
        let status = self.child.try_wait().ok().flatten()?;
        self.kill();
        Some(status)
    }

    fn kill(&mut self) {
        // Once only: after that, the number of the process group may belong to another one.
        if !std::mem::replace(&mut self.ended, true) {
            self.group.kill();
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(unix)]
struct Group(libc::pid_t);

#[cfg(unix)]
impl Group {
    fn prepare(command: &mut Command) {
        std::os::unix::process::CommandExt::process_group(command, 0);
    }

    fn of(child: &Child) -> std::io::Result<Self> {
        match libc::pid_t::try_from(child.id()) {
            // Zero and one would stand for aigent's own group and for every process there is.
            Ok(id) if id > 1 => Ok(Self(id)),
            _ => Err(std::io::Error::other("unexpected process ID")),
        }
    }

    fn kill(&self) {
        // SAFETY: `kill` has no memory effects. A negative ID stands for the process group.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

/// A job object. Windows also ends its processes when the last handle to it closes, so they do not
/// outlive aigent, however it ends.
#[cfg(windows)]
struct Group(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Group {
    fn prepare(_: &mut Command) {}

    /// The process runs for a moment before it is in the job. A child it started by then would not
    /// be in it, but `claude` takes far longer than that to start one.
    fn of(child: &Child) -> std::io::Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: null stands for default security and for no name. The handle is checked before
        // use and has no other owner. The pointer and the size describe `limits`, which outlives
        // the call. The handle of the child is valid as long as `child` is.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let group = Self(OwnedHandle::from_raw_handle(job));
            let limited = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            );
            if limited == 0 || AssignProcessToJobObject(job, child.as_raw_handle()) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(group)
        }
    }

    fn kill(&self) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: the handle is open as long as `self` is.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0.as_raw_handle(), 1)
        };
    }
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// Makes Ctrl-C and the other signals that end a process set the returned flag instead, so that a
/// run can stop its trials and clean up. A second signal ends the process at once.
///
/// For programs, not for libraries: it replaces the signal handlers of the whole process. Pass the
/// flag on as [`ClaudeOptions::cancel`](super::ClaudeOptions::cancel).
pub fn catch_interrupt() -> &'static AtomicBool {
    #[cfg(unix)]
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler does only what a signal handler may do, see there.
        unsafe {
            // A signal that was ignored from the start, as `nohup` does, stays ignored.
            if libc::signal(signal, on_signal as *const () as libc::sighandler_t) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
    #[cfg(windows)]
    // SAFETY: the handler has the required signature and lives as long as the program.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(on_console_event), 1);
    }
    &INTERRUPTED
}

#[cfg(unix)]
extern "C" fn on_signal(signal: libc::c_int) {
    // Runs in the middle of anything: only an atomic and an async-signal-safe call.
    if INTERRUPTED.swap(true, Ordering::SeqCst) {
        // SAFETY: `_exit` may be called from a signal handler.
        unsafe { libc::_exit(128 + signal) };
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_console_event(event: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if INTERRUPTED.swap(true, Ordering::SeqCst) {
        std::process::exit(130);
    }
    if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
        // The window closes or the user logs off. Windows ends the process once this returns.
        std::thread::sleep(Duration::from_secs(4));
    }
    1
}
