#!/usr/bin/env python3
"""Format Rust fenced code blocks in skill Markdown files with cargo-cheers."""

from __future__ import annotations

from pathlib import Path
import re
import subprocess
import sys

RUST_FENCE = re.compile(
    r"(?ms)^(```[ \t]*(?:rust|rs)\b[^\n]*\n)(.*?)(^```[ \t]*(?:\n|$))"
)


BODY_INDENT = " " * 4


def run_cargo_cheers(source: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["cargo-cheers", "fmt", "--stdin", "--rustfmt"],
        input=source,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def format_body(source: str) -> subprocess.CompletedProcess[str]:
    return run_cargo_cheers(f"async fn body() {{\n{source}}}\n")


def dedent_body(formatted: str) -> str:
    lines = formatted.splitlines(keepends=True)[1:-1]
    return "".join(line.removeprefix(BODY_INDENT) for line in lines)


def format_rust(source: str, path: Path) -> str:
    as_file = run_cargo_cheers(source)
    if as_file.returncode == 0:
        return as_file.stdout

    # Many blocks show statements, which only parse inside a function.
    as_body = format_body(source)
    if as_body.returncode == 0:
        body = dedent_body(as_body.stdout)
        # Dedenting changes multi-line strings, and formatting does not indent them back.
        return body if format_body(body).stdout == as_body.stdout else source

    sys.stderr.write(f"{path}: failed to format Rust markdown block\n{source}")
    sys.stderr.write(f"As a file:\n{as_file.stderr}")
    sys.stderr.write(f"As a function body:\n{as_body.stderr}")
    raise SystemExit(1)


def format_file(path: Path) -> bool:
    if not path.exists() or path.suffix != ".md":
        return False

    text = path.read_text(encoding="utf-8")

    def replace(match: re.Match[str]) -> str:
        opener, code, closer = match.groups()
        if not code.strip():
            return match.group(0)
        return opener + format_rust(code, path) + closer

    updated = RUST_FENCE.sub(replace, text)
    if updated == text:
        return False

    path.write_text(updated, encoding="utf-8")
    return True


def main(paths: list[str]) -> int:
    for raw_path in paths:
        path = Path(raw_path)
        if format_file(path):
            print(f"formatted Rust code blocks in {path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
