# Example

```rust
use cheers::prelude::*;

let name = String::from("Ferris");
let page = html! {
    section {
        h1 { "Hello" }
        p { (name) }
        br;
    }
};

assert_eq!(page.render().into_inner(), "<section><h1>Hello</h1><p>Ferris</p><br></section>");

let url = "/profile";
let redirect = html! {
    script { (js_script! { "location.assign(" url ")" }) }
};

assert_eq!(redirect.render().into_inner(), "<script>location.assign('/profile')</script>");
```

# Attributes

A value is a literal, a variable, `(expr)` or `(@&expr)`. `attribute!` builds one from several
parts.

`name[condition]` and `name=value[condition]` render the attribute only when the condition is true,
and `name=[option]` only when the option is `Some`.

Names are checked against the element. A colon stands for the dash in names such as `aria-label`,
and a quoted name isn't checked.

```rust
use cheers::prelude::*;

let id = "save";
let tooltip: Option<&str> = None;
let busy = true;
let button = html! {
    button
        id=id
        aria:label="Save"
        "x-data"=(1 + 1)
        title=[tooltip]
        disabled[busy]
        class="busy"[busy]
    {}
};

assert_eq!(
    button.render().into_inner(),
    r#"<button id="save" aria-label="Save" x-data="2" disabled class="busy"></button>"#
);
```

# Components

A component is a struct that implements `Render`. Its fields are passed like attributes, and a
field alone, such as `title`, takes the variable of that name. Content in braces becomes the
`children` field. With `#[derive(Cheers)]`, fields can have a `#[prop(default(..))]`. These go into
brackets, which are required even when they are empty.

A `Vec`, slice, array or `Option` of components renders without a loop.

```rust
use cheers::prelude::*;

#[derive(Cheers)]
struct Card<'a, R> {
    title: &'a str,
    #[prop(default("note"))]
    kind: &'a str,
    children: R,
}

impl<R: Render> Render for Card<'_, R> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        html! {
            section class=(self.kind) {
                h2 { (self.title) }
                (@&self.children)
            }
        }
        .render_to(buffer);
    }
}

let title = "Hello";
let cards = html! {
    Card title [] { "Welcome" }
    Card title="Careful" [kind="warning"] { "Hot" }
};

assert_eq!(
    cards.render().into_inner(),
    r#"<section class="note"><h2>Hello</h2>Welcome</section><section class="warning"><h2>Careful</h2>Hot</section>"#
);
```

# Control flow

`@let`, `@if`, `@if let`, `@match`, `@for` and `@while` work as in Rust, with markup in their
blocks. They also work in attribute values in braces.

```rust
use cheers::prelude::*;

enum Status {
    Open,
    Closed { by: &'static str },
}

let items = [("Dig", Status::Open), ("Forge", Status::Closed { by: "Balin" })];
let list = html! {
    @let count = items.len();
    @if count == 0 {
        p { "Empty" }
    } @else {
        p { "Items: " (count) }
    }
    ul {
        @for (name, status) in &items {
            li {
                (name) ": "
                @match status {
                    Status::Open => "open"
                    Status::Closed { by } => { "closed by " strong { (by) } }
                }
            }
        }
    }
};

assert_eq!(
    list.render().into_inner(),
    "<p>Items: 2</p><ul><li>Dig: open</li><li>Forge: closed by <strong>Balin</strong></li></ul>"
);
```

# Streaming

`@async` sends the page with the `@else` block in its place, then replaces that with the content
once it is ready. The `@else` block has to render exactly one element. A template with `@async`
returns an `AsyncLazy`, which handlers can return as a response.

```rust
use cheers::{components::Scripts, prelude::*};

async fn load_name() -> String {
    String::from("Ferris")
}

async fn page() -> AsyncLazy<impl AsyncRender> {
    html! {
        @async {
            @let name = load_name().await;
            p { (name) }
        } @else {
            p { "Loading..." }
        }
        Scripts;
    }
}
```

# Datastar attributes

`!name(value)` renders the Datastar attribute `data-name`. Its value is a signal, an action, a
string of JavaScript, or a fragment in braces with the content of `datastar_source!`. Modifiers go
before the value. Unknown names and modifiers are rejected, except for quoted modifiers. Declare
custom events for `!on` with `cheers::define_events!`.

`!signals`, `!computed`, `!attr`, `!class` and `!style` take `key: value` entries.

`!show` also takes `initially`, which says whether the element is visible in the rendered HTML,
before Datastar has loaded.

```rust
use cheers::prelude::*;

#[derive(Cheers)]
struct Counter {
    #[id]
    id: u64,
    #[signal]
    count: i32,
}

impl Render for Counter {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let CounterSignals { signal_count } = self.signals();
        html! {
            div !signals((@&signal_count): (self.count)) {
                button !on:click[prevent, debounce("250ms")]({ (@&signal_count) "++" }) { "Add" }
                button !attr("disabled": { (@&signal_count) " === 0" }) { "Reset" }
                p !show({ (@&signal_count) " > 0" }, initially: self.count > 0) {
                    "Clicked " span !text((@&signal_count)) {} " times"
                }
            }
        }
        .render_to(buffer);
    }
}

assert!(Counter { id: 1, count: 0 }.render().as_inner().contains("display:none"));
```
