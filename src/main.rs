mod cli;

use std::any::Any;

use clap::Parser;

/// The exit code when the reader of the output has gone (`aigent ... | head`): 128 + SIGPIPE, as a
/// shell reports a program that the signal ended.
const OUTPUT_CLOSED: i32 = 141;
/// The exit code of a panic, as the standard library gives it.
const PANICKED: i32 = 101;

fn main() {
    quiet_on_closed_output();
    // The run is unwound, not ended on the spot: what it holds is dropped first, which ends the
    // `claude` processes of a model-backed run and removes the copy of the skill it installed.
    let run = std::panic::catch_unwind(|| {
        let cli = cli::Cli::parse();
        cli::run(cli);
    });
    if let Err(payload) = run {
        // Any other panic has been reported by the hook.
        std::process::exit(match output_closed(payload.as_ref()) {
            true => OUTPUT_CLOSED,
            false => PANICKED,
        });
    }
}

/// True for the panic of `println!` and `eprintln!` when the reader of what they write to has
/// gone. Any other failed print, such as one to a full disk, is not: it must be reported.
fn output_closed(payload: &(dyn Any + Send)) -> bool {
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    message.starts_with("failed printing to std") && CLOSED.iter().any(|e| message.ends_with(e))
}

/// How the message of an I/O error ends when a pipe has no reader. The text before it is in the
/// language of the system; the number is not.
#[cfg(unix)]
const CLOSED: &[&str] = &["(os error 32)"]; // EPIPE
#[cfg(windows)]
const CLOSED: &[&str] = &["(os error 232)", "(os error 109)"]; // ERROR_NO_DATA, ERROR_BROKEN_PIPE
#[cfg(not(any(unix, windows)))]
const CLOSED: &[&str] = &[];

/// Keeps the panic of a print to a closed output quiet: no message and no hint about a
/// backtrace. Every other panic is reported as usual.
fn quiet_on_closed_output() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !output_closed(info.payload()) {
            default(info);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(message: &str) -> bool {
        output_closed(&message.to_string())
    }

    #[test]
    fn only_a_print_to_a_closed_pipe_is_kept_quiet() {
        // What the standard library says for a real error of this kind on this system.
        let pipe = std::io::Error::from_raw_os_error(if cfg!(windows) { 232 } else { 32 });
        assert_eq!(pipe.kind(), std::io::ErrorKind::BrokenPipe);
        assert!(closed(&format!("failed printing to stdout: {pipe}")));
        assert!(closed(&format!("failed printing to stderr: {pipe}")));
        #[cfg(unix)]
        let full = std::io::Error::from_raw_os_error(28);
        #[cfg(not(unix))]
        let full = std::io::Error::other("no space left");
        assert!(!closed(&format!("failed printing to stdout: {full}")));
        assert!(!closed("index out of bounds (os error 32)"));
        assert!(!output_closed(&"anything else"));
    }
}
