use kxed::prelude::*;

#[event(unexpected)]
struct Notice;

#[event(version = 0)]
struct ZeroVersion;

#[event(version = 2, version = 3)]
struct DuplicateVersion;

fn main() {}
