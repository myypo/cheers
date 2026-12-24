```rust
use cheers::prelude::*;

# #[derive(Cheers)]
# struct User {
#     #[id]
#     id: u64,
#     #[signal]
#     name: String,
# }
# let user = User { id: 1, name: String::from("Ferris") };
# let UserSignals { signal_name } = user.signals();
let onclick = datastar_source! {
    "console.log("
    (signal_name)
    ")"
};

html! {
    button !on:click(onclick) { "Log" }
};
```

Join expressions with a `";"` literal, inside an `@if` when one of them is optional:

```rust
use cheers::prelude::*;

let save = datastar_source! { "save()" };
let track = Some(datastar_source! { "track()" });
let onclick = datastar_source! {
    (save)
    @if let Some(track) = track {
        ";"
        (track)
    }
};

assert_eq!(onclick.render().into_inner(), "save();track()");
```
