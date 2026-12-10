mod cli;

use clap::Parser;

/// The exit code when the reader of the output has gone (`aigent ... | head`): 128 + SIGPIPE, as a
/// shell reports a program that the signal ended.
const OUTPUT_CLOSED: i32 = 141;

fn main() {
    quiet_on_closed_output();
    let cli = cli::Cli::parse();
    cli::run(cli);
}

/// Ends the program quietly when its output can no longer be written, instead of with the
/// message and backtrace hint of a panic: `println!` panics when the pipe it writes to is closed.
fn quiet_on_closed_output() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        if message.starts_with("failed printing to std") {
            std::process::exit(OUTPUT_CLOSED);
        }
        default(info);
    }));
}
