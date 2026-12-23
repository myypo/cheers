use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use clap::Args;
use glob::glob;
use ignore::WalkBuilder;

use crate::{FormatOptions, rustfmt::Rustfmt, try_fmt_file};

/// Format cheers macros in Rust files
///
/// Exits with 1 when something could not be formatted. Everything else is still formatted.
#[derive(Args)]
pub struct FmtArgs {
    /// A space separated list of files, directories or globs. Directories are searched for Rust
    /// files, skipping hidden and ignored ones and Cargo's target directory
    #[arg(value_name = "FILE", required_unless_present = "stdin")]
    files: Option<Vec<String>>,

    /// Format stdin and write to stdout
    #[arg(short, long, default_value = "false")]
    stdin: bool,

    /// Comma-separated list of macro names to format (overriding the default Cheers markup macros)
    #[arg(short, long, value_delimiter = ',', default_value = None)]
    macro_names: Option<Vec<String>>,

    /// Write nothing, list what would be reformatted, and exit with 1 if there is anything
    #[arg(long, default_value = "false")]
    check: bool,

    /// Run rustfmt after cheers fmt
    #[arg(long, default_value = "false")]
    rustfmt: bool,

    /// Pass additional arguments to `rustfmt` (requires `rustfmt`)
    #[arg(long, value_delimiter = ' ', requires = "rustfmt")]
    rustfmt_args: Vec<String>,

    /// Maximum line length
    #[arg(long)]
    line_length: Option<usize>,
}

pub fn run(
    FmtArgs {
        files,
        stdin,
        macro_names,
        check,
        rustfmt,
        rustfmt_args,
        line_length,
    }: FmtArgs,
) -> Result<ExitCode> {
    let mut options = FormatOptions::default();
    if let Some(macro_names) = macro_names {
        options.macro_names = macro_names;
    }
    if let Some(line_length) = line_length {
        options.line_length = line_length;
    }

    let mut formatter = Formatter {
        options,
        rustfmt: rustfmt.then(|| Rustfmt::new(rustfmt_args)),
        check,
        failed: false,
    };

    if stdin {
        formatter.format_stdin()?;
    } else {
        for argument in files.unwrap_or_default() {
            match file_paths(&argument) {
                Ok(paths) => {
                    for path in paths {
                        match path {
                            Ok(path) => formatter.format_file(&path),
                            Err(error) => formatter.fail(&argument, &error),
                        }
                    }
                }
                Err(error) => formatter.fail(&argument, &error),
            }
        }
    }

    Ok(if formatter.failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn file_paths(argument: &str) -> Result<Vec<Result<PathBuf>>> {
    let path = Path::new(argument);
    if path.is_file() {
        return Ok(vec![Ok(path.to_path_buf())]);
    }
    if path.is_dir() {
        return Ok(rust_files(path));
    }

    let paths: Vec<_> = glob(argument)
        .context("Failed to read glob pattern")?
        .map(|path| path.map_err(Into::into))
        .collect();
    if paths.is_empty() {
        bail!("No such file");
    }
    Ok(paths)
}

/// The Rust files in `directory`, without hidden and ignored ones and build output.
fn rust_files(directory: &Path) -> Vec<Result<PathBuf>> {
    WalkBuilder::new(directory)
        .require_git(false)
        // The result must not depend on whose machine this runs on.
        .git_global(false)
        .sort_by_file_name(Ord::cmp)
        // Cargo tags its target directory, whatever its name.
        .filter_entry(|entry| entry.depth() == 0 || !entry.path().join("CACHEDIR.TAG").exists())
        .build()
        .map(|entry| Ok(entry?.into_path()))
        .filter(|path| {
            path.as_ref().map_or(true, |path| {
                path.extension() == Some(OsStr::new("rs")) && path.is_file()
            })
        })
        .collect()
}

fn parent_directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    }
}

struct Formatter {
    options: FormatOptions,
    rustfmt: Option<Rustfmt>,
    check: bool,
    failed: bool,
}

impl Formatter {
    fn format_stdin(&mut self) -> Result<()> {
        let name = "<stdin>";
        let source = io::read_to_string(io::stdin()).context("Failed to read from stdin")?;
        let formatted = self.format(&source, name, Path::new("."));

        if self.check {
            self.report_difference(&source, &formatted, name);
        } else {
            print!("{formatted}");
        }
        Ok(())
    }

    fn format_file(&mut self, path: &Path) {
        let name = path.display().to_string();
        let source = match fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => return self.fail(&name, &error.into()),
        };
        let formatted = self.format(&source, &name, parent_directory(path));

        if self.check {
            self.report_difference(&source, &formatted, &name);
        } else if formatted != source
            && let Err(error) = fs::write(path, formatted)
        {
            self.fail(&name, &error.into());
        }
    }

    /// Formats as much of `source` as possible. `directory` is where it
    /// belongs, which selects the edition `rustfmt` parses with.
    fn format(&mut self, source: &str, name: &str, directory: &Path) -> String {
        let formatted = match try_fmt_file(source, &self.options) {
            Ok(formatted) => {
                for error in formatted.macro_errors {
                    self.fail(name, &error);
                }
                formatted.source
            }
            Err(error) => {
                self.fail(name, &error);
                source.to_owned()
            }
        };

        let Some(rustfmt) = &self.rustfmt else {
            return formatted;
        };
        match rustfmt.format(&formatted, directory) {
            Ok(formatted) => formatted,
            Err(error) => {
                self.fail(name, &error);
                formatted
            }
        }
    }

    fn report_difference(&mut self, source: &str, formatted: &str, name: &str) {
        if source != formatted {
            println!("Would reformat {name}");
            self.failed = true;
        }
    }

    fn fail(&mut self, name: &str, error: &anyhow::Error) {
        eprintln!("{name}: {error:#}");
        self.failed = true;
    }
}
