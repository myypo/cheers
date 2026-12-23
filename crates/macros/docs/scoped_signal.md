```rust
use cheers::prelude::*;

#[derive(Cheers)]
struct Projects {
    #[id]
    id: u64,
}

impl Render for Projects {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        scoped_signal!(signal_fetching: bool);
        scoped_signal!(signal_busy);

        html! {
            button !on:click("@get('/items')") !indicator(signal_fetching) { "Refresh" }
            div !show(signal_fetching, initially: false) { "Loading..." }
            p !signals(signal_busy: true) {}
        }
        .render_to(buffer);
    }
}
```
