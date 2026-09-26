#![deny(deprecated)]

use kxed::prelude::*;

#[dispatch]
#[deprecated(note = "use current_call")]
async fn legacy_call(value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

fn main() {
    let _ = legacy_call(1);
}
