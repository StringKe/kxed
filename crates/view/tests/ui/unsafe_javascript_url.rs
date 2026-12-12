use kxed_view::prelude::*;

fn main() {
    let _ = view! {
        <a href="javascript:alert(1)">"xss"</a>
    };
}
