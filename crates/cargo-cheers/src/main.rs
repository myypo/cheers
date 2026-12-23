mod collect;
mod fmt;
mod format;
#[cfg(test)]
mod header_properties;
#[cfg(test)]
mod invariants;
mod print;
mod rustfmt;
mod subsecond;
#[cfg(test)]
mod testing;
mod trivia;
mod unparse;

use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use crop::Rope;
pub use format::FormatOptions;

use crate::{fmt::FmtArgs, subsecond::SubsecondArgs};

pub struct FormattedFile {
    pub source: String,
    /// Macros that failed to parse and were left as written.
    pub macro_errors: Vec<anyhow::Error>,
}

pub fn try_fmt_file(source: &str, options: &format::FormatOptions) -> Result<FormattedFile> {
    let ast = syn::parse_file(source).context("Failed to parse source")?;
    let rope = Rope::from(source);
    let (mut rope, macros) = collect::collect_macros_from_file(&ast, rope, &options.macro_names);
    let (source, macro_errors) = format::format_source(&mut rope, macros, options);

    Ok(FormattedFile {
        source,
        macro_errors,
    })
}

#[derive(Parser)]
#[command(version, about, long_about = None, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Fmt(FmtArgs),
    /// Run a Cheers app through Subsecond hot-patching and morph hot reloads
    Subsecond(SubsecondArgs),
}

fn main() -> Result<ExitCode> {
    let args = std::env::args().enumerate().filter_map(|(i, arg)| {
        if i == 1 && arg == "cheers" {
            None
        } else {
            Some(arg)
        }
    });
    let cli = Cli::parse_from(args);

    match cli.command {
        Commands::Fmt(args) => fmt::run(args),
        Commands::Subsecond(args) => subsecond::run(args).map(|()| ExitCode::SUCCESS),
    }
}
