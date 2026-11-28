#![allow(dead_code)]

use kxed_core::command::Command;

#[derive(Command)]
#[command(name = "Orders replay")]
struct UpperCaseSegment;

#[derive(Command)]
#[command(name = "orders dead_letters")]
struct SnakeCaseSegment;

#[derive(Command)]
#[command(name = "serve now")]
struct ReservedRoot;

#[derive(Command)]
struct MissingName;

#[derive(Command)]
#[command(name = "orders export")]
struct GlobalOption {
    #[arg(long)]
    json: bool,
}

#[derive(Command)]
#[command(name = "orders export")]
struct ReservedShort {
    #[arg(long, short)]
    verbose_rows: bool,
}

#[derive(Command)]
#[command(name = "orders purge", destructive)]
struct DestructiveForce {
    #[arg(long)]
    force: bool,
}

#[derive(Command)]
#[command(name = "orders export")]
struct DuplicateLong {
    #[arg(long = "out")]
    output: Option<String>,
    #[arg(long = "out")]
    target: Option<String>,
}

#[derive(Command)]
#[command(name = "orders export")]
struct DuplicateShort {
    #[arg(long, short)]
    output: Option<String>,
    #[arg(long, short)]
    offset: Option<u64>,
}

#[derive(Command)]
#[command(name = "orders retry")]
struct UnknownConflict {
    #[arg(long, conflicts_with = "ids")]
    all: bool,
}

#[derive(Command)]
#[command(name = "orders show")]
struct TupleFields(u64);

#[derive(Command)]
#[command(name = "orders show")]
struct Generic<T> {
    id: T,
}

#[derive(Command)]
#[command(name = "orders retry", plugin = Billing)]
struct OldOwnerSpelling;

fn main() {}
