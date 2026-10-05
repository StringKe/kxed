use kxed::prelude::*;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, priority = "urgent")]
struct UnknownPriority;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, priority = "low", priority = "high")]
struct DuplicatePriority;

fn main() {}
