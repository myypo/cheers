---
name: cheers
description: "Use this skill when editing an existing cheers fullstack Rust app."
---

# Component model

A component is any Rust value implementing `Render`. `#[derive(Cheers)]` only generates helpers; it does not implement `Render`.

```rust
#[derive(Cheers)]
#[id("input")]
struct TodoRow {
    #[id]
    id: u64,
    #[signal]
    editing: bool,
    title: String,
}

impl Render for TodoRow {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let TodoRowIds { id, id_input } = self.ids();
        let TodoRowSignals { signal_editing } = self.signals();
        html! {
            tr id=id {
                td { (@&self.title) }
                td {
                    input id=id_input !bind(signal_editing);
                }
            }
        }
        .render_to(buffer);
    }
}
```

- Destructure generated names inside `render_to`: `let TodoRowIds { ... } = self.ids();`, `let TodoRowSignals { ... } = self.signals();`, `let TodoRowFormNames { ... } = self.form_names();` instead of using field access like `ids.whatever`. If some of them end up being unused, remove the generating attribute instead of ignoring the unused values.
- Use associated helpers outside the component: `TodoRow::id(7)`, `TodoRow::id_input(7)`, `TodoRow::signal_editing(7)`.
- Build selectors in tests and scripts from those helpers too, e.g. `By::Id(TodoRow::id(7).to_string())`, rather than spelling out generated ids, which change when the struct is renamed.
- `#[signal]` is client-only by default and is not submitted with Datastar action payloads. Use `#[signal(global)]` only when a handler needs to receive that signal value.
- Use generated ids for stable patch targets; use `scoped_signal!` for ad-hoc client-only UI state inside a component method.
- Use `#[prop(default(...))]` with grouped invocation: `Card title="Welcome" [] { ... }` or `[author="myypo"]`.
- Use `#[form]`, `#[form(name: Type)]`, and `#[form_derive(...)]` for generated form types.
- Extract repeated or complex markup into `Render` components.

# Template syntax

Rendering and props:

```rust
html! {
    p { "literal" (owned_or_copy) (@&borrowed) }
    UserCard user=(user.clone());
    Badge label=(@&label);
    Card title="Welcome" [author="myypo"] {
        p { "Child" }
    }
}
```

- `(expr)` moves while `(@&expr)` borrows. Prefer borrowing over cloning when the template only renders a value.

Attributes:

```rust
html! {
    button type="submit" { "Save" }
    section id=id aria:labelledby=heading_id "data-code"=(code) {}
    div class=(attribute! { "btn btn-" (@&kind) }) {}
}
```

- Static: `name="value"`; dynamic: `name=expr`, `name=(expr)`, `name=(@&expr)`.
- Use `aria:label` / `aria:labelledby` for dashed/namespaced attributes; quote arbitrary names.
- Text and attributes are escaped by default. Use `Raw` / `RawAttribute` only for trusted, sanitized content.

Control flow:

```rust
html! {
    @let count = self.items.len();
    @if count == 0 {
        p { "Empty" }
    } @else {
        p { "Items: " (count) }
    }
    @if let Some(name) = self.name {
        p { (name) }
    }
    @match self.status {
        Status::Open => p { "Open" }
        Status::Closed => p { "Closed" }
    }
    ul {
        @for item in &self.items {
            li { (@&item.name) }
        }
    }
}
```

Keep branches small and move complex computation out of templates. Use `@for` when the template wraps or transforms each item. If you already have `Vec<T>`, slices, arrays, or `Option<T>` where `T: Render`, render them directly with `(items)` or `(@&self.items)`. Use `@while` only for condition-based loops.

Datastar attributes:

```rust
cheers::define_events! {
    emoji_click,
    emoji_selected => EmojiSelected {
        unicode: &'static str,
    },
    chat_ping => ChatPing,
}

scoped_signal!(signal_message: String);

html! {
    input !bind(name_signal);
    span !text(name_signal) {}
    div !show(open_signal, initially: false) {}
    button !indicator(fetching_signal) {}
    div !signals(count: 5) !computed(total: { (price) " + " (tax) }) {}
    button !on:click((SaveUserAction { id })) { "Save" }
    button !on:click[prevent, debounce("250ms")]("save()") { "Save" }
    div !on_interval[duration("1s")]({ (count_signal) "++" }) {}
    textarea
        !bind(draft_signal)
        !on:focusout({ "localStorage.setItem('draft', " (draft_signal) ")" }) {}
    details !attr("open": { (open_signal) " ? '' : null" }) {}
    div !signals(signal_message: String::new())
        !on:emoji_selected({ (signal_message) " += evt.detail.unicode" })
    {
        textarea !bind(signal_message) {}
        EmojiSelected unicode="👍" [];  // Emits `emoji-selected` once when rendered.
    }
}
```

Use generated action structs in `!on:*`; do not hardcode generated URLs and signal paths. Register custom Datastar events with `cheers::define_events! { my_event }` before using `!on:my_event(...)`; use `event => Component { detail: Type }` or `event => Component` to also generate a component that emits a `CustomEvent` when rendered. Emitted detail fields are read from `evt.detail`; render event components with required detail props plus `[]` for default event options, or override options with `[target=(EventTarget::Document)]`, `[target=(EventTarget::Window)]`, `[target=(EventTarget::Id(&id))]`, `[target=(EventTarget::Selector("main".into()))]`, `[bubbles=false]`, `[cancelable=true]`, or `[composed=true]`. Datastar expressions are JavaScript fragments. Datastar modifiers go before value parentheses, e.g. `!on:click[prevent]("...")` or `!on_interval[duration("1s")]("...")`; unquoted modifier names are checked against known plugin modifiers, while quoted names like `["future"]` opt out for custom/new modifiers.

Common attributes: `!bind` for two-way input binding, `!signals` for initial/local values, `!computed` for read-only derived values, `!text`/`!show`/`!attr`/`!class`/`!style` for reactive DOM state, `!indicator` for fetch state, `!init`/`!effect` for side effects, `!preserve_attr` and `!ignore_morph` for morphing edge cases, and `!on:event` for events. Use the cheers crate docs when additional Datastar attribute details are needed.

`!show` additionally requires `initially:`, a Rust `bool` answering the same question for the server-rendered markup, since Datastar only applies `data-show` once it has loaded; both halves of a complementary pair state it, such as `initially: url.is_some()` against `initially: url.is_none()`. It renders `display:none` appended to any `style` the element already has, so that `style` must not set `display` itself.

Datastar signals cannot hold `null`: assigning `null` or `undefined` to a signal, or patching it to `null` with `PatchSignals::remove` or `.set(sig, None)`, deletes it without updating its bindings, which keep showing the old value, and the next read recreates it as `''`. Use a sentinel such as `false` for "no value" and map it back where the value is sent to the server, as in `$sig === false ? null : $sig`. `Option` does not render in Datastar expressions or `js_script!`: give a value a default or sentinel first, and render an optional fragment as `(fragment.ok_or(()))`.

`!indicator(sig)` is true while any fetch started from its element runs, not only the one meant. When a form carries an indicator (for example to disable its submit button while pending), keep other actions off the form element and put them on the element that triggers them, such as `!on:input` on the input; a form-content-type action there still serializes the closest form.

Use inline `{ ... }` fragments directly in Datastar attributes. Use `datastar_source!` only when the JavaScript fragment needs to be stored, reused, or passed around as a value:

```rust
let clear_draft = datastar_source! {
    "localStorage.removeItem('draft')"
};
html! {
    button !on:click(clear_draft) { "Discard draft" }
}
```

In inline Datastar fragments and `datastar_source!`, string literals are raw JavaScript source, interpolated Rust strings render as JS string literals, and signals/action values render in `DatastarSource` context. Keep expressions small; prefer actions/patches/signals over large inline scripts.

To run several expressions from one attribute, join them inside the fragment, never by pushing a separator through `dangerously_get_string()`: `!on:click({ (SaveAction) ";" (track) })`, or, when the second part is optional, `datastar_source! { (save) @if let Some(track) = track { ";" (track) } }`.

When the same `!attr` or `!style` entries go on several elements, build them once with `datastar_object!`, which takes the same `key: value` entries, and spread it with `..`. Later entries override spread keys. Only `datastar_object!` values can be spread, and a spread can't be conditional. In these entries and in `!computed`, every value must render something: an `@if` needs an `@else`, and an interpolated value must not be empty, which the macro can't check:

```rust
let busy = datastar_object! { "disabled": (@&signal_saving), "aria-busy": (@&signal_saving) };
html! {
    button !attr(..(@&busy)) { "Save" }
    button !attr(..(@&busy), "disabled": { (@&signal_saving) " || !" (@&signal_valid) }) {
        "Publish"
    }
}
```

Use `js_script!` for JavaScript source that will run from a `<script>` body, such as `ExecuteScript::new(js_script! { ... })` or an inline `script { (js_script! { ... }) }`. The body of a JavaScript `script` in `html!` (no `type`, `type="module"`, or a JavaScript MIME type) is already in this context, so `script { "..." }` literals are raw JavaScript and interpolated strings become JS string literals. Don't wrap `js_script!` output in `Raw`; use `RawScript` only for trusted script source. A `script` with any other `type` (JSON-LD, import maps) is a data block and its body renders as ordinary HTML text. This context does not HTML-attribute-escape JavaScript operators and escapes interpolated values so they cannot terminate the surrounding `<script>` element. Use `ExecuteScript::dangerously_from_string(...)` only for trusted raw script source.

Prefer a `CssBundle` over inline `style` elements. In an `html!` `style` body, literals are raw CSS and Rust strings don't compile: interpolate numbers, `CssString(s)`, `CssIdent(s)` or an `ElementId`, and use `RawStyle` only for trusted CSS text, such as an inlined stylesheet in a standalone page.

Suspense:

```rust
html! {
    @async {
        @let data = load_data().await;
        p { (data) }
    } @else {
        p { "Loading..." }
    }
}
```

Use `@async` for streamed initial rendering with accessible, layout-stable fallbacks. Use `EventStream` for long-lived updates after initial response.

# State and app wiring

Prefer use-case-oriented state, either generic over a concrete implementation or using `Arc<dyn Trait>` when dynamic dispatch is a better fit:

```rust
trait StaffTheMiningCrew: Send + Sync {
    fn briefing(&self) -> ShiftBriefing;
}
#[derive(Clone)]
struct Ctx {
    crew: Arc<dyn StaffTheMiningCrew>,
}
```

Keep traits use-case-specific, not generic `Backend`. Handlers should extract state/path/form data, call the use case, then render a component or return a patch/event.

Full pages are better rendered through a shared layout/base component with `Doctype`, renderable `CssBundle` handles, and `Scripts`. Include `Scripts` on pages using actions, patches, signals, Datastar attributes, streams, or other Cheers client behavior; pure read-only pages do not need it.

With `Config::csp(Csp::strict())`, browsers block scripts without the response's nonce. `script` elements in `html!`, `Scripts`, `JsBundle` and `ExecuteScript` need nothing; use `cheers::csp::nonce()` for scripts written as raw HTML. Routes, fallbacks and layers added after `cheers::router::new` need `cheers::csp::protect` as the outermost layer. Do not cache rendered HTML that contains scripts, or render a page's scripts in a `tokio::spawn` task.

Use `const BASE_CSS: CssBundle = include_css!("./base.css")` for shared CSS and render it only in layouts/pages that need it. Use separate `CssBundle` handles for page-specific CSS so shared CSS stays browser-cacheable. Use `include_svg_sprite! { ... }` for global SVG, render `SvgSpritePreload` in the `<head>` of layouts whose pages use `SvgSymbol` if SVG sprite preload is needed, skip it where they do not, since an unused preload is a wasted request. Use `router::svg_sprite_url()` to preload outside of rendering, such as a `Link: <url>;, and `const PATH_JS_BUNDLE: JsBundle = include_js_bundle!("./path.js")` for scoped optimized JS.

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

Actions generate `...Action` types. `Path<_>` arguments become action fields/path segments. `Form<_>` or `#[form]` makes the generated action string include form content-type options; do not add those manually. When a form action is triggered outside the form it should serialize, render it with `.options(ActionOptions::new().form_id(GeneratedComponent::id(...)))` for a generated form id or `.options(ActionOptions::new().form_selector("..."))` for an explicit CSS selector.

Put a form's action on the form with `!on:submit`, not on a `type="button"` button inside it: otherwise pressing Enter submits the form natively and reloads the page, and debug builds report a diagnostic naming the form.

When adding a field to a generated form, keep the `#[form(...)]` declaration, `self.form_names()` destructuring, input `name=...` attributes, and handler `Form<GeneratedForm>` type in sync.

```rust
#[action(PUT)]
async fn update_user(Path(id): Path<u64>, Form(form): Form<UserForm>) -> PatchElements {
    PatchElements::new().element(UserRow::from_form(id, form))
}
html! {
    form !on:submit((UpdateUserAction { id: user.id })) {
        button type="submit" { "Save" }
    }
}
```

- `PatchElements`: when the rendered element has the target id, the default outer morph is enough. Add `.id(generated_id)` / `.selector(...)` only when targeting something other than the rendered element's own id or when one response must target multiple elements. Set `.mode(...)` only for non-default operations such as `Inner`, `Replace`, `Append`, `Prepend`, `Before`, `After`, or `Remove`. A patch whose selector or ids match nothing on the page is a diagnostic in debug builds; mark one whose target may legitimately be absent, such as a badge only some pages render or a panel the user may have closed, with `.optional()`.
- `PatchSignals`: `.set(signal, value)`, `.remove(signal)`, `.only_if_missing()` for small values already read by the page.
- `EventBatch`: return `EventBatch::new().with(...)` for several `PatchElements`, `PatchSignals`, or `ExecuteScript` in one response; `push`/`extend` for conditional or looped events.
- Navigation from an action: return axum's `Redirect::to(url)`; `cheers::router::new` turns a redirect answering a Datastar request into a real browser navigation, including to another origin. Do not hand-write a `location.assign` script for it. When a layer added to the router `cheers::router::new` returns can redirect, such as an auth guard, also apply `from_fn(cheers::router::datastar_redirect)` as the outermost layer.
- `EventStream`: long-lived server push; the response ends when its source ends. `GET` streams close while the tab is hidden and rerun the handler when it is shown; use `.options(ActionOptions::new().open_when_hidden(true))` to keep them open. `EventStream::from_stream(stream)` forwards an existing `Stream` of events. `EventStream::spawn(|tx| async move { tx.send(..)?; Ok::<_, SendError>(()) })` runs a task that is cancelled when the client disconnects; prefer it over `tokio::spawn` + `select!` on `tx.closed()`. `EventStream::channel()` only when several tasks or a server-wide hub hold senders. Do not use it to batch events a handler computes before returning; use `EventBatch`.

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
