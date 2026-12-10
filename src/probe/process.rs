//! Runs a command, reads its output a line at a time, and ends it with everything it started.
//!
//! Std can end only the process it spawned. To end its children too, the command gets its own
//! process group on Unix and its own job object on Windows. This file holds the system calls for
//! that, and for noticing Ctrl-C: a process group of its own also means that Ctrl-C in the terminal
//! no longer reaches the command, so aigent has to pass it on.
//!
//! On Unix the signal handler itself ends the running groups. It does not leave that to the threads
//! that wait for them, because the process may be ended before they get to it.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::atomic::{AtomicI32, AtomicU64};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often a quiet command is checked for a cancellation and for its exit.
const TICK: Duration = Duration::from_millis(50);
/// How long to wait for output after the command has exited. Its pipes normally close at once.
const GRACE: Duration = Duration::from_secs(2);
/// Longest line that is kept in memory. The events of `claude` are far shorter.
const MAX_LINE: usize = 16 << 20;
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
/// until that returns true. Then it is ended, and `on_line` still gets the lines it had written by
/// then, as it does after the time limit. However the command ends, every process it started is gone
/// afterwards, except those that left its process group (Unix).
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
    // No deadline if the time limit is beyond what the clock can hold.
    let deadline = Instant::now().checked_add(timeout);
    let in_time = |at: Instant| deadline.is_none_or(|deadline| at <= deadline);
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
        let left = deadline.map_or(Duration::MAX, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        match lines.recv_timeout(left.min(TICK)) {
            // A line counts from when it arrived, however long it waited here.
            Ok((line, at)) if in_time(at) => {
                if on_line(&line) {
                    tree.kill();
                    pass_rest(&lines, on_line);
                    return Ok(End::Stopped);
                }
            }
            Ok((line, _)) => {
                tree.kill();
                on_line(&line);
                pass_rest(&lines, on_line);
                return Ok(End::TimedOut);
            }
            Err(RecvTimeoutError::Timeout) if left.is_zero() => {
                tree.kill();
                pass_rest(&lines, on_line);
                return Ok(End::TimedOut);
            }
            Err(RecvTimeoutError::Timeout) => match exited {
                Some((_, at)) if at.elapsed() > GRACE => break,
                Some(_) => {}
                None => exited = tree.exit_status().map(|status| (status, Instant::now())),
            },
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // On Unix a signal ends the command before anything here has looked at the flag. That is a
    // cancellation, not an output that ended by itself.
    if cancelled() {
        return Ok(End::Cancelled);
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

/// Passes on the lines that a command had written when it was ended. The pipe closes with it, unless
/// a process that has left its group holds it open.
fn pass_rest(lines: &Receiver<Line>, mut on_line: impl FnMut(&[u8]) -> bool) {
    let end = Instant::now() + GRACE;
    while let Ok((line, at)) = lines.recv_timeout(TICK) {
        on_line(&line);
        if at > end {
            break;
        }
    }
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

/// A line of output and when it arrived.
type Line = (Vec<u8>, Instant);

/// Reads lines on a thread of their own. The thread ends with the pipe, or when the receiver is
/// dropped and the next line comes. It is not joined, so nothing can keep it from going away.
fn read_lines(stdout: Option<impl Read + Send + 'static>) -> Receiver<Line> {
    let (sender, receiver) = sync_channel(64);
    if let Some(stdout) = stdout {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(line) = read_line(&mut reader, MAX_LINE) {
                if sender.send((line, Instant::now())).is_err() {
                    break;
                }
            }
        });
    }
    receiver
}

/// Reads a line, of which no more than `limit` bytes are kept. Returns `None` at the end.
fn read_line(reader: &mut impl BufRead, limit: usize) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut part = Vec::new();
    loop {
        part.clear();
        let read = reader.take(64 << 10).read_until(b'\n', &mut part).ok()?;
        let space = limit.saturating_sub(line.len());
        line.extend_from_slice(&part[..part.len().min(space)]);
        if part.ends_with(b"\n") || (read == 0 && !line.is_empty()) {
            return Some(line);
        }
        if read == 0 {
            return None;
        }
    }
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
        if !self.ended && !Group::has_exited(&mut self.child) {
            return None;
        }
        self.kill();
        self.child.try_wait().ok().flatten()
    }

    fn kill(&mut self) {
        // Once only, and before the process is waited for: after that, the number of the process
        // group may belong to another one.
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

/// Number of commands that can run at the same time.
pub(crate) const MAX_RUNNING: usize = 256;

/// The process groups that are running, for the signal handler. Zero is a free place.
#[cfg(unix)]
static RUNNING: [AtomicI32; MAX_RUNNING] = [const { AtomicI32::new(0) }; MAX_RUNNING];

/// The number of a process group, which is in [`RUNNING`].
#[cfg(unix)]
struct Group(libc::pid_t);

#[cfg(unix)]
impl Group {
    fn prepare(command: &mut Command) {
        std::os::unix::process::CommandExt::process_group(command, 0);
    }

    fn of(child: &Child) -> std::io::Result<Self> {
        let id = match libc::pid_t::try_from(child.id()) {
            // Zero and one would stand for aigent's own group and for every process there is.
            Ok(id) if id > 1 => id,
            _ => return Err(std::io::Error::other("unexpected process ID")),
        };
        let free = |place: &AtomicI32| {
            place
                .compare_exchange(0, id, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        };
        // A signal that came just before this has not ended the group, but it has set the flag that
        // `run` looks at next.
        if RUNNING.iter().any(free) {
            Ok(Self(id))
        } else {
            Err(std::io::Error::other("too many commands at the same time"))
        }
    }

    /// Whether the process has exited. It is not waited for, so its number stays taken.
    fn has_exited(child: &mut Child) -> bool {
        // SAFETY: all zeros is a valid `siginfo_t`, and the pointer to it is valid for the call.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            let result = libc::waitid(libc::P_PID, child.id() as libc::id_t, &mut info, options);
            result == 0 && info.si_signo != 0
        }
    }

    fn kill(&self) {
        // SAFETY: `kill` has no memory effects. A negative ID stands for the process group.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
        for place in &RUNNING {
            let _ = place.compare_exchange(self.0, 0, Ordering::SeqCst, Ordering::SeqCst);
        }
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

    fn has_exited(child: &mut Child) -> bool {
        matches!(child.try_wait(), Ok(Some(_)))
    }

    fn kill(&self) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: the handle is open as long as `self` is.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0.as_raw_handle(), 1)
        };
    }
}

/// The name of this machine.
#[cfg(unix)]
pub(crate) fn host_name() -> Option<String> {
    let mut name = [0_u8; 256];
    // SAFETY: the pointer and the size describe `name`.
    let result = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) };
    let name = std::ffi::CStr::from_bytes_until_nul(&name).ok()?;
    let name = name.to_str().ok().filter(|name| !name.is_empty())?;
    (result == 0).then(|| name.to_string())
}

/// The name of this machine.
#[cfg(not(unix))]
pub(crate) fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|name| !name.is_empty())
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// How long after the first signal another Ctrl-C ends the process without cleaning up. Signals
/// that come together are one wish: a shell that closes may send two at once, and `kill` with the
/// process and its group another two.
const DELIBERATE_MS: u64 = 1000;

/// Makes Ctrl-C and the other signals that end a process set the returned flag instead, so that a
/// run can stop its trials and clean up. On Unix they also end the running `claude` processes at
/// once. Another Ctrl-C, a second or more later, ends the process without cleaning up.
///
/// For programs, not for libraries: it replaces the signal handlers of the whole process. Pass the
/// flag on as [`ClaudeOptions::cancel`](super::ClaudeOptions::cancel).
pub fn catch_interrupt() -> &'static AtomicBool {
    #[cfg(unix)]
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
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

/// When the first signal came, in milliseconds of the monotonic clock. Zero: none came.
#[cfg(unix)]
static FIRST_SIGNAL: AtomicU64 = AtomicU64::new(0);

/// Runs in the middle of anything, so it does nothing but use atomics and call functions that are
/// async-signal-safe: `clock_gettime`, `kill` and `_exit`.
#[cfg(unix)]
extern "C" fn on_signal(signal: libc::c_int) {
    // SAFETY: `clock_gettime` gets a valid pointer, and `kill` has no memory effects. `errno` is
    // put back for the code that was interrupted.
    unsafe {
        let errno = errno_location();
        let before = errno.map(|errno| *errno);
        let mut now: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now);
        let now = (now.tv_sec as u64) * 1000 + (now.tv_nsec as u64) / 1_000_000;

        INTERRUPTED.store(true, Ordering::SeqCst);
        for place in &RUNNING {
            let group = place.load(Ordering::SeqCst);
            if group > 1 {
                libc::kill(-group, libc::SIGKILL);
            }
        }
        let first = FIRST_SIGNAL.compare_exchange(0, now, Ordering::SeqCst, Ordering::SeqCst);
        if let Err(first) = first {
            if signal == libc::SIGINT && now.saturating_sub(first) >= DELIBERATE_MS {
                libc::_exit(128 + signal);
            }
        }
        if let (Some(errno), Some(before)) = (errno, before) {
            *errno = before;
        }
    }
}

/// Where the calling thread keeps `errno`, on the systems where that is known here.
#[cfg(unix)]
unsafe fn errno_location() -> Option<*mut libc::c_int> {
    #[cfg(target_os = "linux")]
    return Some(libc::__errno_location());
    #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
    return Some(libc::__error());
    #[cfg(not(any(target_os = "linux", target_vendor = "apple", target_os = "freebsd")))]
    None
}

/// Runs on a thread of its own. The running commands need nothing here: their job ends with aigent.
#[cfg(windows)]
unsafe extern "system" fn on_console_event(event: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    static FIRST_EVENT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    INTERRUPTED.store(true, Ordering::SeqCst);
    let first = FIRST_EVENT.get_or_init(Instant::now);
    if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
        // The window closes or the user logs off. Windows ends the process once this returns.
        std::thread::sleep(Duration::from_secs(4));
    } else if first.elapsed() >= Duration::from_millis(DELIBERATE_MS) {
        std::process::exit(130);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_limit_that_the_clock_cannot_hold_is_no_limit() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.arg("--list");
        let mut lines = 0;
        let end = run(
            &mut command,
            Duration::MAX,
            || false,
            |_| {
                lines += 1;
                false
            },
        );
        assert!(matches!(end, Ok(End::Closed { .. })), "{end:?}");
        assert!(lines > 0);
    }

    #[test]
    fn long_lines_are_cut_and_the_next_one_is_whole() {
        let text = format!("{}\nnext\nlast", "x".repeat(200_000));
        let mut reader = BufReader::new(text.as_bytes());
        assert_eq!(read_line(&mut reader, 100).unwrap(), [b'x'; 100]);
        assert_eq!(read_line(&mut reader, 100).unwrap(), b"next\n");
        assert_eq!(read_line(&mut reader, 100).unwrap(), b"last");
        assert_eq!(read_line(&mut reader, 100), None);
        let mut reader = BufReader::new(text.as_bytes());
        assert_eq!(read_line(&mut reader, MAX_LINE).unwrap().len(), 200_001);
    }
}
