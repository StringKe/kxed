use kxed_view::prelude::*;

fn main() {
    let _ = view! {
        <div href="https://example.com">"invalid"</div>
    };
}
