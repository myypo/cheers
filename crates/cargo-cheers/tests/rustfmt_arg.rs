use anyhow::Result;
use assert_cmd::cargo;
use assert_fs::{TempDir, prelude::*};
use predicates::str::contains;

mod shared;

use shared::{
    assert_file_contents, assert_formatted_file, assert_formatted_stdin, write_named_temp_file,
};

static IN_FILE: &str = r#"use maud::{DOCTYPE, Markup, html};

/// A basic header with a dynamic `page_title`.
fn header(page_title: &str) -> Markup {html!{(DOCTYPE) meta charset="utf-8";title{(page_title)}} }

/// A static footer.
fn footer() -> Markup { html!{footer{a href="rss.atom"{"RSS Feed"}}} }

/// The final Markup, including `header` and `footer`.
///
/// Additionally takes a `greeting_box` that's `Markup`, not `&str`.
pub fn page(title: &str, greeting_box: Markup) -> Markup { html!{(header(title)) h1{(title)}(greeting_box)(footer())} }
"#;

static OUT_FILE: &str = r#"use maud::{DOCTYPE, Markup, html};

/// A basic header with a dynamic `page_title`.
fn header(page_title: &str) -> Markup {
    html! {
        (DOCTYPE)
        meta charset="utf-8";
        title { (page_title) }
    }
}

/// A static footer.
fn footer() -> Markup {
    html! {
        footer {
            a href="rss.atom" { "RSS Feed" }
        }
    }
}

/// The final Markup, including `header` and `footer`.
///
/// Additionally takes a `greeting_box` that's `Markup`, not `&str`.
pub fn page(title: &str, greeting_box: Markup) -> Markup {
    html! {
        (header(title))
        h1 { (title) }
        (greeting_box)
        (footer())
    }
}
"#;

#[test]
fn execute_rustfmt_on_files() -> Result<()> {
    assert_formatted_file("sample.rs", IN_FILE, OUT_FILE, &["--rustfmt"])
}

#[test]
fn execute_rustfmt_on_stdin() -> Result<()> {
    assert_formatted_stdin(IN_FILE, OUT_FILE, &["--rustfmt"])
}

static UNFORMATTED_RUST: &str = "fn  main() {}\n";

#[test]
fn rustfmt_failure_fails_the_run_and_keeps_the_macro_formatting() -> Result<()> {
    let file = write_named_temp_file("sample.rs", "fn a() { html!{p{\"a\"}} }\n")?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt", "--rustfmt-args=--no-such-option"])
        .arg(file.path())
        .assert()
        .code(1)
        .stderr(contains("sample.rs: rustfmt"));

    assert_file_contents(file.path(), "fn a() { html! {\n    p { \"a\" }\n} }\n")
}

#[test]
fn check_includes_rustfmt_changes_only_when_asked() -> Result<()> {
    let file = write_named_temp_file("sample.rs", UNFORMATTED_RUST)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check"])
        .arg(file.path())
        .assert()
        .success();
    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check", "--rustfmt"])
        .arg(file.path())
        .assert()
        .code(1);

    assert_file_contents(file.path(), UNFORMATTED_RUST)
}

/// A workspace whose `new` member inherits edition 2024 and whose `old` member is on 2021.
fn write_workspace() -> Result<TempDir> {
    let workspace = TempDir::new()?;
    workspace.child("Cargo.toml").write_str(
        "[workspace]\nresolver = \"3\"\nmembers = [\"new\", \"old\"]\n\
         [workspace.package]\nedition = \"2024\"\n",
    )?;
    workspace
        .child("new/Cargo.toml")
        .write_str("[package]\nname = \"new\"\nedition.workspace = true\n")?;
    workspace.child("new/src/lib.rs").write_str("")?;
    workspace
        .child("old/Cargo.toml")
        .write_str("[package]\nname = \"old\"\nedition = \"2021\"\n")?;
    workspace.child("old/src/lib.rs").write_str("")?;
    Ok(workspace)
}

#[test]
fn rustfmt_uses_the_edition_of_the_package_each_file_belongs_to() -> Result<()> {
    let workspace = write_workspace()?;
    let new = workspace.child("new/src/lib.rs");
    new.write_str("async  fn a() {}\n")?;
    let old = workspace.child("old/src/lib.rs");
    old.write_str("fn  a(gen: u8) {}\n")?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt"])
        .arg(workspace.path())
        .assert()
        .success();

    assert_file_contents(new.path(), "async fn a() {}\n")?;
    assert_file_contents(old.path(), "fn a(gen: u8) {}\n")
}

#[test]
fn rustfmt_uses_the_edition_of_the_current_directory_for_stdin() -> Result<()> {
    let workspace = write_workspace()?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt", "--stdin"])
        .current_dir(workspace.child("new/src").path())
        .write_stdin("async  fn a() {}\n")
        .assert()
        .success()
        .stdout("async fn a() {}\n");

    Ok(())
}

#[test]
fn edition_passed_to_rustfmt_wins_over_the_package_edition() -> Result<()> {
    let workspace = write_workspace()?;

    for edition in [
        "--rustfmt-args=--edition 2024",
        "--rustfmt-args=--edition=2024",
    ] {
        cargo::cargo_bin_cmd!("cargo-cheers")
            .args(["fmt", "--rustfmt", "--stdin", edition])
            .current_dir(workspace.child("old").path())
            .write_stdin("fn  a() { if let 1 = 1 && true {} }\n")
            .assert()
            .success()
            .stdout("fn a() {\n    if let 1 = 1\n        && true\n    {}\n}\n");
    }

    Ok(())
}

#[test]
fn rustfmt_still_runs_on_syntax_only_it_can_parse() -> Result<()> {
    let workspace = write_workspace()?;
    let file = workspace.child("old/src/lib.rs");
    file.write_str("fn  a(async: u8) {}\n")?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt", "--rustfmt-args=--edition 2015"])
        .arg(file.path())
        .assert()
        .code(1)
        .stderr(contains("lib.rs: Failed to parse source"));

    assert_file_contents(file.path(), "fn a(async: u8) {}\n")
}

#[test]
fn rustfmt_runs_on_a_package_missing_from_the_workspace_members() -> Result<()> {
    let workspace = write_workspace()?;
    workspace
        .child("fixture/Cargo.toml")
        .write_str("[package]\nname = \"fixture\"\nedition.workspace = true\n")?;
    let file = workspace.child("fixture/src/lib.rs");
    file.write_str("async  fn a() {}\n")?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt"])
        .arg(file.path())
        .current_dir(workspace.path())
        .assert()
        .success();

    assert_file_contents(file.path(), "async fn a() {}\n")
}

#[test]
fn rustfmt_uses_the_edition_of_the_workspace_a_package_points_to() -> Result<()> {
    let root = TempDir::new()?;
    root.child("workspace/Cargo.toml").write_str(
        "[workspace]\nmembers = [\"../member\"]\n[workspace.package]\nedition = \"2024\"\n",
    )?;
    root.child("member/Cargo.toml").write_str(
        "[package]\nname = \"member\"\nworkspace = \"../workspace\"\nedition = { workspace = true }\n",
    )?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt", "--stdin"])
        .current_dir(root.child("member").path())
        .write_stdin("async  fn a() {}\n")
        .assert()
        .success()
        .stdout("async fn a() {}\n");

    Ok(())
}

#[test]
fn rustfmt_assumes_2015_for_a_package_without_an_edition() -> Result<()> {
    let package = TempDir::new()?;
    package
        .child("Cargo.toml")
        .write_str("[package]\nname = \"package\"\n")?;
    package
        .child("rustfmt.toml")
        .write_str("edition = \"2024\"\n")?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt", "--stdin"])
        .current_dir(package.path())
        .write_stdin("fn  a(gen: u8) {}\n")
        .assert()
        .success()
        .stdout("fn a(gen: u8) {}\n");

    Ok(())
}

#[cfg(unix)]
#[test]
fn rustfmt_uses_the_edition_of_a_symlinked_manifest() -> Result<()> {
    let workspace = write_workspace()?;
    for member in ["new", "old"] {
        let manifest = workspace.child(member).child("Cargo.toml");
        let target = workspace.child(format!("manifests/{member}.toml"));
        target.write_str(&std::fs::read_to_string(manifest.path())?)?;
        std::fs::remove_file(manifest.path())?;
        std::os::unix::fs::symlink(target.path(), manifest.path())?;
    }
    let new = workspace.child("new/src/lib.rs");
    new.write_str("async  fn a() {}\n")?;
    let old = workspace.child("old/src/lib.rs");
    old.write_str("fn  a(gen: u8) {}\n")?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--rustfmt", "."])
        .current_dir(workspace.path())
        .assert()
        .success();

    assert_file_contents(new.path(), "async fn a() {}\n")?;
    assert_file_contents(old.path(), "fn a(gen: u8) {}\n")
}
