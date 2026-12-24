```rust
use cheers::prelude::*;

#[derive(Cheers)]
#[id("input")]
struct TodoItem {
    #[id]
    id: u64,
    #[signal]
    done: bool,
    #[form]
    title: String,
}

impl Render for TodoItem {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let TodoItemIds { id, id_input } = self.ids();
        let TodoItemSignals { signal_done } = self.signals();
        let TodoItemFormNames { form_title } = self.form_names();

        html! {
            label for=id_input {
                input id=id type="checkbox" !bind(signal_done) name=(form_title);
            }
        }
        .render_to(buffer);
    }
}

let rendered = TodoItem {
    id: 1,
    done: false,
    title: String::from("Write docs"),
}
.render()
.into_inner();

assert!(rendered.contains("id=\"todo_item-1\""));
assert!(rendered.contains("for=\"todo_item-1-input\""));
assert!(rendered.contains("data-bind=\"_todo_item['1']['done']\""));
assert!(rendered.contains("name=\"title\""));
```
