use std::{
    fs,
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
use toml::{Table, Value};

/// Runs `rustfmt` over sources passed through stdin, where it cannot tell their edition itself
/// and assumes 2015.
pub struct Rustfmt {
    args: Vec<String>,
}

impl Rustfmt {
    pub fn new(args: Vec<String>) -> Self {
        Self { args }
    }

    /// Formats `source` with the edition of the package that `directory` belongs to.
    pub fn format(&self, source: &str, directory: &Path) -> Result<String> {
        let mut command = Command::new("rustfmt");
        command.args(&self.args);
        if !self.args.iter().any(|arg| is_edition_arg(arg))
            && let Some(edition) = package_edition(directory)?
        {
            command.args(["--edition", &edition]);
        }

        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("Failed to run rustfmt")?;

        let written = child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(source.as_bytes());
        let output = child
            .wait_with_output()
            .context("Failed to read the output of rustfmt")?;

        if !output.status.success() {
            bail!("rustfmt failed with {}", output.status);
        }
        written.context("Failed to write to rustfmt")?;

        String::from_utf8(output.stdout).context("rustfmt printed invalid UTF-8")
    }
}

fn is_edition_arg(arg: &str) -> bool {
    arg == "--edition" || arg.starts_with("--edition=")
}

/// The edition of the package `directory` belongs to, or `None` outside of any package.
///
/// Read from the manifests because `cargo metadata` rejects packages Cargo cannot build, such as
/// fixtures missing from the members of the workspace around them.
fn package_edition(directory: &Path) -> Result<Option<String>> {
    let directory = directory.canonicalize()?;
    for ancestor in directory.ancestors() {
        let Some(manifest) = read_manifest(ancestor)? else {
            continue;
        };
        let Some(package) = manifest.get("package") else {
            return Ok(workspace_edition(&manifest));
        };
        return match package.get("edition") {
            None => Ok(Some("2015".to_owned())),
            Some(Value::String(edition)) => Ok(Some(edition.clone())),
            Some(_) => inherited_edition(ancestor, package).map(Some),
        };
    }
    Ok(None)
}

fn inherited_edition(directory: &Path, package: &Value) -> Result<String> {
    let root = match package.get("workspace").and_then(Value::as_str) {
        Some(root) => read_manifest(&directory.join(root))?,
        None => {
            let mut root = None;
            for ancestor in directory.ancestors() {
                root = read_manifest(ancestor)?.filter(|it| it.contains_key("workspace"));
                if root.is_some() {
                    break;
                }
            }
            root
        }
    };
    root.as_ref().and_then(workspace_edition).with_context(|| {
        format!(
            "{} inherits its edition, but its workspace has none",
            directory.join("Cargo.toml").display()
        )
    })
}

fn workspace_edition(manifest: &Table) -> Option<String> {
    let edition = manifest.get("workspace")?.get("package")?.get("edition")?;
    edition.as_str().map(str::to_owned)
}

fn read_manifest(directory: &Path) -> Result<Option<Table>> {
    let path = directory.join("Cargo.toml");
    if !path.is_file() {
        return Ok(None);
    }
    fs::read_to_string(&path)
        .map_err(anyhow::Error::from)
        .and_then(|manifest| Ok(manifest.parse()?))
        .with_context(|| format!("Failed to read {}", path.display()))
        .map(Some)
}
