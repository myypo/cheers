```rust
use cheers::prelude::*;

let sprite = svg! {
    svg viewBox="0 0 16 16" xml:lang="en" {
        defs {
            symbol id="icon-check" viewBox="0 0 16 16" {
                path d="M6.5 11.2 3.3 8l-1.1 1.1 4.3 4.3L14 5.9l-1.1-1.1z";
            }
        }
    }
};

assert!(sprite.render().into_inner().contains("<symbol id=\"icon-check\""));
```
