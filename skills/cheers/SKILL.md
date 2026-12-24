---
name: cheers
description: "Use this skill when editing an existing cheers fullstack Rust app."
---

This skill says what to choose and what goes wrong silently. The crate docs say what each item does and accepts: read an item's docs before using it for the first time. To read them in the source of the version the app uses, find it with:

```bash
cargo metadata --format-version 1 | jq -r '.packages[] | select(.name | IN("cheers", "cheers-macros")) | .manifest_path'
```

- Template syntax: `docs/html.md` in `cheers-macros`, with the other macros next to it. Read it before writing templates.
- `#[derive(Cheers)]` and `#[action]`: `src/lib.rs` in `cheers-macros`.
- Datastar attributes such as `!bind`, and their modifiers: `src/validation/attributes.rs` in `cheers`.

# Components

```rust
use axum::extract::{Form, Path};
use cheers::prelude::*;

#[derive(Cheers)]
#[form(title: String)]
struct TodoRow {
    #[id]
    id: u64,
    #[signal]
    saving: bool,
    title: String,
}

impl Render for TodoRow {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let TodoRowIds { id } = self.ids();
        let TodoRowSignals { signal_saving } = self.signals();
        let TodoRowFormNames { form_title } = self.form_names();
        html! {
            form id=id !on:submit((RenameTodoAction { id: self.id })) !indicator(signal_saving) {
                input name=form_title value=(@&self.title) aria:label="Title";
                button type="submit" !attr("disabled": signal_saving) { "Save" }
            }
        }
        .render_to(buffer);
    }
}

#[action(PUT)]
async fn rename_todo(Path(id): Path<u64>, Form(form): Form<TodoRowForm>) -> PatchElements {
    PatchElements::new().element(TodoRow {
        id,
        saving: false,
        title: form.title,
    })
}
```

- Destructure generated names inside `render_to`, as above, instead of using field access like `ids.whatever`. If some of them end up being unused, remove the generating attribute instead of ignoring the unused values.
- Outside the component, use the associated functions, such as `TodoRow::id(7)` and `TodoRow::signal_saving(7)`. Build selectors in tests and scripts from them too, e.g. `By::Id(TodoRow::id(7).to_string())`: generated ids change when the struct is renamed.
- `#[signal]` values are not submitted with actions. Use `#[signal(global)]` only when a handler needs to receive the value.
- Use generated ids for stable patch targets and `scoped_signal!` for ad-hoc client-only UI state inside a component method.
- When adding a field to a form, keep `#[form(...)]`, the `self.form_names()` destructuring, the inputs and the handler's `Form<...>` type in sync.
- Extract repeated or complex markup into `Render` components.

# Templates

- Prefer borrowing with `(@&expr)` over cloning when the template only renders a value.
- Render a `Vec`, slice, array or `Option` of components directly. Use `@for` when the template wraps or transforms each item.
- Keep branches small and move complex computation out of templates.
- Use `Raw`, `RawAttribute`, `RawScript`, `RawStyle` and `ExecuteScript::dangerously_from_string` only for trusted content. Don't wrap `js_script!` output in `Raw`: a `script` element takes it directly.
- Prefer a `CssBundle` over inline `style` elements.
- Use `@async` for streamed initial rendering with accessible, layout-stable fallbacks, and `EventStream` for long-lived updates after the initial response.

# Datastar attributes

- Render generated action structs in `!on:*`; do not hardcode their URLs or signal paths.
- Keep expressions small; prefer actions, patches and signals over large inline scripts. Write a fragment in braces in the attribute. Use `datastar_source!` only for one that is stored, reused or passed around, and `datastar_object!` for `!attr` or `!style` entries shared by several elements.
- Join expressions inside the fragment, as in `!on:click({ (save) ";" (track) })`, never by pushing a separator through `dangerously_get_string()`.
- Values in `!attr`, `!style`, `!computed` and `datastar_object!` entries must not render to nothing, which breaks the attribute and which the macros can't always notice.
- Signals cannot hold `null`: setting one to `null`, `undefined` or `None` deletes it, and what is bound to it keeps showing the old value. Use a sentinel such as `false` for "no value" and map it back where the value is sent to the server, as in `$sig === false ? null : $sig`.
- `!indicator` is true while any fetch started from its element runs. When a form has one, put its other actions on the elements that trigger them, such as `!on:input` on the input.

# State and app wiring

Prefer use-case-oriented state, either generic over a concrete implementation or using `Arc<dyn Trait>` when dynamic dispatch is a better fit:

```rust
use std::sync::Arc;

struct ShiftBriefing;

trait StaffTheMiningCrew: Send + Sync {
    fn briefing(&self) -> ShiftBriefing;
}

#[derive(Clone)]
struct Ctx {
    crew: Arc<dyn StaffTheMiningCrew>,
}
```

Keep traits use-case-specific, not generic `Backend`. Handlers should extract state/path/form data, call the use case, then render a component or return a patch/event.

Full pages are better rendered through a shared layout/base component with `Doctype`, `CssBundle` handles, and `Scripts`. Without `Scripts`, actions, patches, signals, Datastar attributes and streams silently do nothing; pure read-only pages do not need it.

Keep shared CSS and page-specific CSS in separate `include_css!` bundles, so that shared CSS stays browser-cacheable, and render each only in the layouts/pages that need it. Use `include_js_bundle!` for page-specific JS. Render `SvgSpritePreload` only in layouts whose pages use `SvgSymbol`, since an unused preload is a wasted request.

# Dynamic behavior

Choose the smallest layer that works:

1. Normal navigation: anchor, form submit, redirect.
2. `#[action]` returning `PatchElements`: default for structural server-rendered HTML updates.
3. Generated `#[signal]` values or `scoped_signal!`: small client-side state/display values.
4. `EventBatch`: several events in one action response; `EventStream`: long-lived server push.
5. `ExecuteScript`: last resort for dynamic/server-pushed imperative code.
6. Const JS bundle: reusable static client helpers when there is a lot of JS.

Keep backend state authoritative; do not mirror broad backend state into signals by default.

# Actions, patches, signals, streams

- Put a form's action on the form with `!on:submit`, not on a `type="button"` button inside it: otherwise pressing Enter submits the form natively and reloads the page. For an action triggered outside the form it should serialize, name the form with `ActionOptions::form_id`.
- When a patched element has the target's id, `PatchElements` needs no `.id(...)`, `.selector(...)` or `.mode(...)`. Add them only to target something else or for operations such as `Append` or `Remove`.
- A patch that matches nothing on the page changes nothing, which debug builds report. Mark it with `.optional()` only when the target may legitimately be absent.
- Navigate from an action by returning axum's `Redirect::to(url)`, not with a hand-written `location.assign` script. A layer added to the router `cheers::router::new` returns that can redirect, such as an auth guard, needs `cheers::router::datastar_redirect` around it.
- Do not use `EventStream` to batch events a handler computes before returning; use `EventBatch`. Prefer `EventStream::from_stream` or `EventStream::spawn`, and use `channel` only when several tasks or a server-wide hub hold senders.
- `GET` streams close while the tab is hidden and rerun the handler when it is shown, so make the handler safe to rerun or set `ActionOptions::open_when_hidden`.

# Testing

Read `testing.md` when adding or changing tests.

# Validation

After editing Cheers templates, format changed files, for example:

```bash
cargo cheers fmt --rustfmt <edited-files-or-directories>
```

It exits with 1 and names the file and line when a macro does not parse. In CI, add `--check` to list unformatted files without writing them.

Before finishing, run the app's normal checks, such as relevant `cargo test`, `cargo clippy`, or project-specific validation.

# Pitfalls

- Use generated `...Action` types and generated ids; do not hardcode generated action URLs or specific patch ids.
- Keep semantic HTML and ARIA correct.
