use kxed::prelude::*;

#[event]
struct Notice;

#[on(Notice, twice)]
async fn unknown(_event: Notice) {}

#[on(Notice, once, once)]
async fn duplicate(_event: Notice) {}

#[on(Notice, once = true)]
async fn valued(_event: Notice) {}

#[on(Notice, once, identity = "audit.notice")]
async fn named_but_not_durable(_event: Notice) {}

#[on(Notice, durable, aliases = [old_name])]
async fn unquoted_alias(_event: Notice) -> Result<(), AppErr> {
    Ok(())
}

fn main() {}
