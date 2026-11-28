use kxed::prelude::*;

#[event]
struct Notice;

#[on(Notice)]
async fn observe(_event: Notice) -> bool {
    true
}

fn main() {}
