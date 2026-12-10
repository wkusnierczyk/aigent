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

/// True for the panic of `println!` and `eprintln!` when what they write to is closed.
fn output_closed(payload: &(dyn Any + Send)) -> bool {
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    message.starts_with("failed printing to std")
}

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
