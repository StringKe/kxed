use kxed::prelude::*;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter)]
struct Declared;

impl NormalTask for Declared {
    async fn run(self, _context: TaskContext) -> Result<(), String> {
        Ok(())
    }
}

const _: () = assert!(<Declared as kxed::TaskSpec>::DEAD_LETTER);

#[task(mode = "map", child = Declared, error = String, max_input = 64, max_result = 64, dead_letter)]
struct MapWithDeadLetter;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter = true)]
struct DeadLetterWithValue;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter, dead_letter)]
struct DuplicateDeadLetter;

fn main() {}
