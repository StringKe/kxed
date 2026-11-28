use kxed::prelude::*;

#[event]
struct Notice;

#[on(Notice, twice)]
async fn unknown(_event: Notice) {}

#[on(Notice, every_process, every_process)]
async fn duplicate(_event: Notice) {}

#[on(Notice, every_process = true)]
async fn valued(_event: Notice) {}

/// `once` 是缺省投递方式，写出来会被要求删掉。
#[on(Notice, once)]
async fn explicit_once(_event: Notice) {}

#[on(Notice, durable, identity = "audit.notice")]
async fn renamed_identity(_event: Notice) -> Result<(), AppErr> {
    Ok(())
}

#[on(Notice, name = "audit.notice")]
async fn named_but_not_durable(_event: Notice) {}

#[on(Notice, durable, aliases = [old_name])]
async fn unquoted_alias(_event: Notice) -> Result<(), AppErr> {
    Ok(())
}

fn main() {}
