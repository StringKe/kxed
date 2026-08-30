use kxed::prelude::*;

struct Notice;

#[on(Notice)]
fn observe(_event: Notice) {}

fn main() {}
