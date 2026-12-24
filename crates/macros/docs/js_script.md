```rust
use cheers::prelude::*;

let url = "/profile";
let script = ExecuteScript::new(js_script! {
    "window.location.assign("
    url
    ");"
});
```
