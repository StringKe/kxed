use kxed::prelude::*;

#[task(mode = "map", child = (), error = String, max_input = 64, max_result = 64, queue = "reports")]
struct MapWithQueue;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, queue = "two words")]
struct InvalidQueueName;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, queue = "a", queue = "b")]
struct DuplicateQueue;

fn main() {}
