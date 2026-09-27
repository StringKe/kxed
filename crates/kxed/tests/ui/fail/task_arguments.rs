use kxed::prelude::*;

#[task(output = (), error = String, max_input = 64, max_result = 64)]
struct MissingMode;

#[task(mode = "normal", output = (), max_input = 64, max_result = 64)]
struct MissingError;

#[task(mode = "normal", output = (), error = String, max_result = 64)]
struct MissingInputLimit;

#[task(mode = "normal", output = (), error = String, max_input = 64)]
struct MissingResultLimit;

#[task(mode = "normal", error = String, max_input = 64, max_result = 64)]
struct NormalWithoutOutput;

#[task(mode = "normal", output = (), child = (), error = String, max_input = 64, max_result = 64)]
struct NormalWithChild;

#[task(mode = "map", error = String, max_input = 64, max_result = 64)]
struct MapWithoutChild;

#[task(mode = "map", child = (), output = (), error = String, max_input = 64, max_result = 64)]
struct MapWithOutput;

#[task(mode = "map_reduce", output = (), error = String, max_input = 64, max_result = 64)]
struct MapReduceWithoutChild;

#[task(mode = "map_reduce", child = (), error = String, max_input = 64, max_result = 64)]
struct MapReduceWithoutOutput;

#[task(mode = "normal", mode = "map", output = (), error = String, max_input = 64, max_result = 64)]
struct DuplicateArgument;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, retries = 3)]
struct UnsupportedArgument;

#[task(mode = "stream", output = (), error = String, max_input = 64, max_result = 64)]
struct UnknownMode;

#[task(mode = "normal", output = (), error = String, max_input = 70000, max_result = 64, kind = 70000)]
struct InvalidInteger;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Generic<T>(T);

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, version = 0)]
struct ZeroVersion;

fn main() {}
