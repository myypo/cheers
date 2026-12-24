```rust
use cheers::prelude::*;
use axum::extract::Path;

#[action(POST)]
async fn save_user(Path(id): Path<u64>) {}

let action = SaveUserAction { id: 7 };
assert_eq!(action.render().into_inner(), "@post('/cheers/actions/save_user/~7')");
```
