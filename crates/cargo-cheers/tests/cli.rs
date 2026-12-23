use anyhow::Result;
use assert_cmd::cargo;
use assert_fs::prelude::*;
use predicates::{prelude::*, str::contains};

mod shared;
use shared::{
    assert_file_contents, assert_formatted_file, assert_formatted_stdin, write_named_temp_file,
};

static IN_FILE: &str = r#"
use cheers::prelude::*;

/// A basic header with a dynamic `page_title`.
fn header(page_title: &str) -> impl Render {
    html!{(DOCTYPE) meta charset="utf-8";title{(page_title)}}
}

/// A static footer.
fn footer() -> impl Render {
    html!{footer{a href="rss.atom"{"RSS Feed"}}}
}

/// The final Markup, including `header` and `footer`.
///
/// Additionally takes a `greeting_box` that implements `Render`, not `&str`.
pub fn page(title: &str, greeting_box: impl Render) -> impl Render {
    html!{(header(title)) h1{(title)}(greeting_box)(footer())}
}
"#;

static OUT_FILE: &str = r#"
use cheers::prelude::*;

/// A basic header with a dynamic `page_title`.
fn header(page_title: &str) -> impl Render {
    html! {
        (DOCTYPE)
        meta charset="utf-8";
        title { (page_title) }
    }
}

/// A static footer.
fn footer() -> impl Render {
    html! {
        footer {
            a href="rss.atom" { "RSS Feed" }
        }
    }
}

/// The final Markup, including `header` and `footer`.
///
/// Additionally takes a `greeting_box` that implements `Render`, not `&str`.
pub fn page(title: &str, greeting_box: impl Render) -> impl Render {
    html! {
        (header(title))
        h1 { (title) }
        (greeting_box)
        (footer())
    }
}
"#;

static SVG_IN_FILE: &str = r#"
use cheers::prelude::*;

fn sprite() -> impl Render {
    svg!{svg viewBox="0 0 16 16" xmlns:sprite="urn:cheers:test" xml:lang="en"{defs{symbol id="icon-check" viewBox="0 0 16 16"{path d="M0 0";}}}}
}
"#;

static SVG_OUT_FILE: &str = r#"
use cheers::prelude::*;

fn sprite() -> impl Render {
    svg! {
        svg viewBox="0 0 16 16" xmlns:sprite="urn:cheers:test" xml:lang="en" {
            defs {
                symbol id="icon-check" viewBox="0 0 16 16" {
                    path d="M0 0";
                }
            }
        }
    }
}
"#;

#[test]
fn format_file_from_argument() -> Result<()> {
    assert_formatted_file("sample.rs", IN_FILE, OUT_FILE, &[])
}

#[test]
fn format_multiple_files_from_argument() -> Result<()> {
    // Given
    let file_1 = write_named_temp_file("sample_1.rs", IN_FILE)?;
    let file_2 = write_named_temp_file("sample_2.rs", IN_FILE)?;

    // When
    let mut cmd = cargo::cargo_bin_cmd!("cargo-cheers");
    cmd.arg("fmt").arg(file_1.path()).arg(file_2.path());

    // Then
    cmd.assert().success();
    assert_file_contents(file_1.path(), OUT_FILE)?;
    assert_file_contents(file_2.path(), OUT_FILE)?;

    Ok(())
}

#[test]
fn format_dir_from_argument() -> Result<()> {
    // Given
    let directory = assert_fs::TempDir::new()?;
    let file_1 = directory.child("sample_1.rs");
    file_1.write_str(IN_FILE)?;
    let file_2 = directory.child("sample_2.rs");
    file_2.write_str(IN_FILE)?;

    // When
    let mut cmd = cargo::cargo_bin_cmd!("cargo-cheers");
    cmd.arg("fmt").arg(directory.path());

    // Then
    cmd.assert().success();
    assert_file_contents(file_1.path(), OUT_FILE)?;
    assert_file_contents(file_2.path(), OUT_FILE)?;

    Ok(())
}

#[test]
fn format_file_from_stdin() -> Result<()> {
    assert_formatted_stdin(IN_FILE, OUT_FILE, &[])
}

#[test]
fn format_svg_macro_by_default() -> Result<()> {
    assert_formatted_file("sprite.rs", SVG_IN_FILE, SVG_OUT_FILE, &[])
}

static CUSTOM_MACRO_IN_FILE: &str = r#"
use cheers::prelude::*;

fn header(page_title: &str) -> impl Render {
    custom!{(DOCTYPE) meta charset="utf-8";title{(page_title)}}
}

fn footer() -> impl Render {
    module::custom!{footer{a href="rss.atom"{"RSS Feed"}}}
}

fn sidebar() -> impl Render {
    html!{div class="sidebar"{p{"This should not be formatted"}}}
}

pub fn page(title: &str, greeting_box: impl Render) -> impl Render {
    custom!{(header(title)) h1{(title)}(greeting_box)(footer())(sidebar())}
}
"#;

static CUSTOM_MACRO_OUT_FILE: &str = r#"
use cheers::prelude::*;

fn header(page_title: &str) -> impl Render {
    custom! {
        (DOCTYPE)
        meta charset="utf-8";
        title { (page_title) }
    }
}

fn footer() -> impl Render {
    module::custom! {
        footer {
            a href="rss.atom" { "RSS Feed" }
        }
    }
}

fn sidebar() -> impl Render {
    html!{div class="sidebar"{p{"This should not be formatted"}}}
}

pub fn page(title: &str, greeting_box: impl Render) -> impl Render {
    custom! {
        (header(title))
        h1 { (title) }
        (greeting_box)
        (footer())
        (sidebar())
    }
}
"#;

#[test]
fn format_file_with_custom_macro_names() -> Result<()> {
    assert_formatted_file(
        "sample.rs",
        CUSTOM_MACRO_IN_FILE,
        CUSTOM_MACRO_OUT_FILE,
        &["--macro-names", "custom,module::custom"],
    )
}

#[test]
fn format_stdin_with_custom_macro_names() -> Result<()> {
    assert_formatted_stdin(
        CUSTOM_MACRO_IN_FILE,
        CUSTOM_MACRO_OUT_FILE,
        &["--macro-names", "custom,module::custom"],
    )
}

#[test]
fn format_file_with_custom_macro_names_short_arg() -> Result<()> {
    assert_formatted_file(
        "sample.rs",
        CUSTOM_MACRO_IN_FILE,
        CUSTOM_MACRO_OUT_FILE,
        &["-m", "custom,module::custom"],
    )
}

static LONG_LINE_IN_FILE: &str = r#"
use cheers::prelude::*;

fn test() -> impl Render {
    html!{div class="very-long-class-name" id="super-long-id-name"{p data_attr="value"{"Content"}}}
}
"#;

static LONG_LINE_OUT_FILE_SHORT_LENGTH: &str = r#"
use cheers::prelude::*;

fn test() -> impl Render {
    html! {
        div class="very-long-class-name"
            id="super-long-id-name"
        {
            p data_attr="value" { "Content" }
        }
    }
}
"#;

static LONG_LINE_OUT_FILE_LONG_LENGTH: &str = r#"
use cheers::prelude::*;

fn test() -> impl Render {
    html! {
        div class="very-long-class-name" id="super-long-id-name" {
            p data_attr="value" { "Content" }
        }
    }
}
"#;

#[test]
fn format_file_with_short_line_length() -> Result<()> {
    assert_formatted_file(
        "sample.rs",
        LONG_LINE_IN_FILE,
        LONG_LINE_OUT_FILE_SHORT_LENGTH,
        &["--line-length", "50"],
    )
}

#[test]
fn format_file_with_long_line_length() -> Result<()> {
    assert_formatted_file(
        "sample.rs",
        LONG_LINE_IN_FILE,
        LONG_LINE_OUT_FILE_LONG_LENGTH,
        &["--line-length", "200"],
    )
}

#[test]
fn format_stdin_with_line_length() -> Result<()> {
    assert_formatted_stdin(
        LONG_LINE_IN_FILE,
        LONG_LINE_OUT_FILE_SHORT_LENGTH,
        &["--line-length", "50"],
    )
}

static BROKEN_MACRO_IN_FILE: &str = r#"
fn broken() -> impl Render {
    html!{div class= {}}
}

fn footer() -> impl Render {
    html!{footer{"RSS Feed"}}
}
"#;

static BROKEN_MACRO_OUT_FILE: &str = r#"
fn broken() -> impl Render {
    html!{div class= {}}
}

fn footer() -> impl Render {
    html! {
        footer { "RSS Feed" }
    }
}
"#;

static INVALID_RUST: &str = "fn main( {\n";

#[test]
fn macro_that_fails_to_parse_fails_the_run_and_the_rest_is_formatted() -> Result<()> {
    let broken = write_named_temp_file("broken.rs", BROKEN_MACRO_IN_FILE)?;
    let valid = write_named_temp_file("valid.rs", IN_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .arg("fmt")
        .arg(broken.path())
        .arg(valid.path())
        .assert()
        .code(1)
        .stderr(contains("broken.rs: line 3"));

    assert_file_contents(broken.path(), BROKEN_MACRO_OUT_FILE)?;
    assert_file_contents(valid.path(), OUT_FILE)
}

#[test]
fn files_that_cannot_be_read_or_parsed_fail_the_run_and_the_rest_is_formatted() -> Result<()> {
    let invalid = write_named_temp_file("invalid.rs", INVALID_RUST)?;
    let not_utf8 = assert_fs::NamedTempFile::new("not_utf8.rs")?;
    not_utf8.write_binary(&[0xff, 0xfe])?;
    let valid = write_named_temp_file("valid.rs", IN_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .arg("fmt")
        .arg(invalid.path())
        .arg(not_utf8.path())
        .arg(valid.path())
        .assert()
        .code(1)
        .stderr(contains("invalid.rs: ").and(contains("not_utf8.rs: ")));

    assert_file_contents(invalid.path(), INVALID_RUST)?;
    assert_file_contents(valid.path(), OUT_FILE)
}

#[test]
fn stdin_that_fails_to_parse_is_echoed_and_fails_the_run() {
    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--stdin"])
        .write_stdin(INVALID_RUST)
        .assert()
        .code(1)
        .stdout(INVALID_RUST)
        .stderr(contains("<stdin>: "));
}

#[test]
fn argument_that_matches_no_file_fails_the_run() -> Result<()> {
    let directory = assert_fs::TempDir::new()?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .arg("fmt")
        .arg(directory.child("missing.rs").path())
        .assert()
        .code(1)
        .stderr(contains("missing.rs"));

    cargo::cargo_bin_cmd!("cargo-cheers")
        .arg("fmt")
        .arg(directory.path())
        .assert()
        .success();

    Ok(())
}

#[test]
fn format_paths_containing_glob_characters() -> Result<()> {
    let directory = assert_fs::TempDir::new()?;
    let nested = directory.child("[id]/page.rs");
    nested.write_str(IN_FILE)?;
    let file = directory.child("[slug].rs");
    file.write_str(IN_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .arg("fmt")
        .arg(directory.child("[id]").path())
        .arg(file.path())
        .assert()
        .success();

    assert_file_contents(nested.path(), OUT_FILE)?;
    assert_file_contents(file.path(), OUT_FILE)
}

#[test]
fn check_lists_unformatted_files_without_writing_them() -> Result<()> {
    let unformatted = write_named_temp_file("unformatted.rs", IN_FILE)?;
    let formatted = write_named_temp_file("already_done.rs", OUT_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check"])
        .arg(unformatted.path())
        .arg(formatted.path())
        .assert()
        .code(1)
        .stdout(contains("unformatted.rs").and(contains("already_done.rs").not()));

    assert_file_contents(unformatted.path(), IN_FILE)
}

#[test]
fn check_succeeds_silently_when_everything_is_formatted() -> Result<()> {
    let formatted = write_named_temp_file("sample.rs", OUT_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check"])
        .arg(formatted.path())
        .assert()
        .success()
        .stdout("")
        .stderr("");

    Ok(())
}

#[test]
fn check_fails_on_a_macro_that_fails_to_parse() -> Result<()> {
    let broken = write_named_temp_file("broken.rs", BROKEN_MACRO_OUT_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check"])
        .arg(broken.path())
        .assert()
        .code(1)
        .stdout("")
        .stderr(contains("broken.rs: line 3"));

    Ok(())
}

#[test]
fn check_stdin_reports_instead_of_printing_the_source() {
    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check", "--stdin"])
        .write_stdin(IN_FILE)
        .assert()
        .code(1)
        .stdout("Would reformat <stdin>\n");

    cargo::cargo_bin_cmd!("cargo-cheers")
        .args(["fmt", "--check", "--stdin"])
        .write_stdin(OUT_FILE)
        .assert()
        .success()
        .stdout("");
}

#[test]
fn directory_skips_hidden_ignored_and_cache_directories() -> Result<()> {
    let project = assert_fs::TempDir::new()?;
    project.child(".gitignore").write_str("/ignored\n")?;
    project
        .child("build/CACHEDIR.TAG")
        .write_str("Signature: 8a477f597d28d172789f06886806bc55\n")?;
    let skipped = [".hidden/a.rs", "ignored/a.rs", "build/a.rs"].map(|path| project.child(path));
    for file in &skipped {
        file.write_str(INVALID_RUST)?;
    }
    let source = project.child("src/target/a.rs");
    source.write_str(IN_FILE)?;

    cargo::cargo_bin_cmd!("cargo-cheers")
        .arg("fmt")
        .arg(project.path())
        .assert()
        .success();
    assert_file_contents(source.path(), OUT_FILE)?;

    for file in &skipped {
        cargo::cargo_bin_cmd!("cargo-cheers")
            .arg("fmt")
            .arg(file.path())
            .assert()
            .code(1);
    }

    Ok(())
}
