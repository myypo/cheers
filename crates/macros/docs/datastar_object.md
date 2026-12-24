```rust
use cheers::prelude::*;

# #[derive(Cheers)]
# struct Draft {
#     #[id]
#     id: u64,
#     #[signal]
#     saving: bool,
#     #[signal]
#     valid: bool,
# }
# let draft = Draft { id: 1, saving: false, valid: true };
# let DraftSignals { signal_saving, signal_valid } = draft.signals();
let busy = datastar_object! {
    "disabled": (@&signal_saving),
    "aria-busy": (@&signal_saving),
};

html! {
    button !attr(..(@&busy)) { "Save" }
    button !attr(..(@&busy), "disabled": { (@&signal_saving) " || !" (@&signal_valid) }) {
        "Publish"
    }
};
```
