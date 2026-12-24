use std::{fs, path::Path};

use anyhow::{Context, Error, bail};

fn main() -> Result<(), Error> {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .context("read CARGO_MANIFEST_DIR env var to infer vendor path")?;
    let vendor_dir = Path::new(&manifest_dir).join("vendor/datastar/src");
    if !vendor_dir.exists() {
        bail!("vendor dir does not exist: {}", vendor_dir.display());
    }

    let out_dir = std::env::var("OUT_DIR")
        .context("read OUT_DIR env var to infer the datastar_modules.rs destination")?;
    let dest_path = Path::new(&out_dir).join("datastar_modules.rs");

    let mut code = String::from("&[\n");

    println!("cargo:rerun-if-changed={}", vendor_dir.display());

    for entry in walkdir::WalkDir::new(&vendor_dir).sort_by(|a, b| a.file_name().cmp(b.file_name()))
    {
        let entry = entry.context("read vendor dir entry")?;
        if !entry.file_type().is_file() {
            continue;
        }

        let path = entry.path();
        println!("cargo:rerun-if-changed={}", path.display());
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };

        if !name.ends_with(".ts") || name.ends_with(".d.ts") {
            continue;
        }

        let relative_path = path
            .strip_prefix(&vendor_dir)
            .context("make path relative to vendor dir")?;
        let module_name = relative_path
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/");

        let absolute_path = path.to_string_lossy().replace('\\', "/");
        code.push_str(&format!(
            "    ({module_name:?}, include_str!({absolute_path:?})),\n"
        ));
    }

    code.push_str("]\n");

    fs::write(&dest_path, &code).context("write file listing the vendored datastar modules")?;

    Ok(())
}
