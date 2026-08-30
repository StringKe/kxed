use kxed::prelude::*;

#[event]
struct Notice;

#[on(Notice)]
async fn observe(_event: Notice) -> Result<(), AppErr> {
    Ok(())
}

fn main() {}
