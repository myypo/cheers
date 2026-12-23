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
