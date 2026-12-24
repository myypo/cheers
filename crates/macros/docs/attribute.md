```rust
use cheers::macros::attribute;
use cheers::prelude::*;

let kind = String::from("primary");
let class = attribute! { "btn btn-" (kind) };
let page = html! {
    button class=class { "Save" }
};

assert_eq!(page.render().into_inner(), r#"<button class="btn btn-primary">Save</button>"#);
```
