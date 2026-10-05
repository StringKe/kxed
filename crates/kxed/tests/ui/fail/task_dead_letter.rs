use kxed::prelude::*;

#[task(mode = "map", child = (), error = String, max_input = 64, max_result = 64, dead_letter)]
struct MapWithDeadLetter;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter = true)]
struct DeadLetterWithValue;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter, dead_letter)]
struct DuplicateDeadLetter;

fn main() {}
