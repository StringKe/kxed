use kxed::prelude::*;
use kxed::{TaskPriority, TaskSpec};

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, dead_letter, priority = "high", queue = "reports")]
struct Urgent;

impl NormalTask for Urgent {
    async fn run(self, _context: TaskContext) -> Result<(), String> {
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Ordinary;

impl NormalTask for Ordinary {
    async fn run(self, _context: TaskContext) -> Result<(), String> {
        Ok(())
    }
}

/// 死信与优先级只改执行策略，不进入 wire 形状指纹。
#[test]
fn strategy_arguments_set_declaration_constants() {
    const { assert!(<Urgent as TaskSpec>::DEAD_LETTER) };
    assert_eq!(<Urgent as TaskSpec>::PRIORITY, TaskPriority::High);
    const { assert!(!<Ordinary as TaskSpec>::DEAD_LETTER) };
    assert_eq!(<Ordinary as TaskSpec>::PRIORITY, TaskPriority::Normal);
    assert_eq!(<Urgent as TaskSpec>::QUEUE, "reports");
    assert_eq!(
        <Ordinary as TaskSpec>::QUEUE,
        kxed::limits::DEFAULT_TASK_QUEUE
    );
    assert_eq!(Urgent::__KXED_TASK_SHAPE, Ordinary::__KXED_TASK_SHAPE);
}
