use kxed::prelude::*;

#[event(name = "")]
struct EmptyName;

#[event(name = "a b")]
struct SpacedName;

#[event(name = "one", name = "two")]
struct DuplicateName;

#[event(identity = "")]
struct EmptyIdentity;

#[event(identity = "orders created")]
struct SpacedIdentity;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, identity = "")]
struct EmptyTaskIdentity;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, identity = "task id")]
struct SpacedTaskIdentity;

#[dispatch(identity = "dispatch id")]
async fn spaced_dispatch() -> std::result::Result<(), AppErr> {
    Ok(())
}

fn main() {}
