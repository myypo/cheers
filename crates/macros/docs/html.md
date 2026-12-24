```rust
use cheers::prelude::*;

let name = String::from("Ferris");
let page = html! {
    section {
        h1 { "Hello" }
        p { (name) }
    }
};

assert_eq!(page.render().into_inner(), "<section><h1>Hello</h1><p>Ferris</p></section>");

let url = "/profile";
let redirect = html! {
    script { (js_script! { "location.assign(" url ")" }) }
};

assert_eq!(redirect.render().into_inner(), "<script>location.assign('/profile')</script>");
```
