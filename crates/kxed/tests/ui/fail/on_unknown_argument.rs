use kxed::prelude::*;

#[event]
struct Notice;

#[on(Notice, twice)]
async fn unknown(_event: Notice) {}

#[on(Notice, once, once)]
async fn duplicate(_event: Notice) {}

#[on(Notice, once = true)]
async fn valued(_event: Notice) {}

fn main() {}
