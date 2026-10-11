use kxed_core::command::Command;

/// 声明了参数却忘了写 `impl Command`。
#[derive(Command)]
#[command(name = "orders replay")]
struct ReplayOrder {
    order: u64,
}

fn main() {}
