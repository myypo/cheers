```rust
use cheers::prelude::*;
use axum::extract::Path;

#[action(POST)]
async fn save_user(Path(id): Path<u64>) {}

let action = SaveUserAction { id: 7 };
assert_eq!(action.render().into_inner(), "@post('/cheers/actions/save_user/7')");
```

An action that takes a form belongs in the form's `!on:submit`:

```rust
use cheers::prelude::*;
use axum::extract::{Form, Path};

#[derive(Cheers)]
#[form(name: String)]
struct Profile {
    #[id]
    id: u64,
}

impl Render for Profile {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let ProfileIds { id } = self.ids();
        let ProfileFormNames { form_name } = self.form_names();
        html! {
            form id=id !on:submit((RenameUserAction { id: self.id })) {
                input name=form_name;
                button type="submit" { "Save" }
            }
        }
        .render_to(buffer);
    }
}

#[action(PUT)]
async fn rename_user(Path(id): Path<u64>, Form(form): Form<ProfileForm>) -> PatchElements {
    println!("{id} is now {}", form.name);
    PatchElements::new().element(Profile { id })
}
```
