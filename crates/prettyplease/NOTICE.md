# NOTICE

This crate is a fork of prettyplease that can print an expression or pattern from a given column
against a given line length. It also keeps an or-pattern's leading `|`, breaks a slice pattern
like a tuple pattern, measures text in characters rather than bytes, prints no space before a `:`
in a macro call it can't parse, such as `json!({ "a": 1 })`, and prints a closure body it puts in
braces as the statement it becomes, so that formatting its output again leaves it unchanged.

- Original work: <https://github.com/dtolnay/prettyplease>
- Upstream sync/base: `prettyplease` 0.2.37
- Copyright: David Tolnay
- License: MIT OR Apache-2.0
- License texts:
  - [`LICENSES/prettyplease-MIT.txt`](LICENSES/prettyplease-MIT.txt)
  - [`LICENSES/prettyplease-Apache-2.0.txt`](LICENSES/prettyplease-Apache-2.0.txt)
