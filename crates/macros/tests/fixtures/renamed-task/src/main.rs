use serde::{Deserialize, Serialize};
use task_runtime::{task, NormalTask, TaskCtx, TaskDeclaration, TaskSpec};

#[derive(Serialize, Deserialize)]
struct RenamedTask(u32);

#[task(max_input = 128, max_result = 128)]
impl NormalTask for RenamedTask {
    async fn run(self, _: &TaskCtx) -> Result<u32, task_runtime::__AppErr> {
        Ok(self.0 + 1)
    }
}

#[derive(Serialize, Deserialize)]
struct StableTask;

/// 显式 name 让持久记录在类型改名后仍能被认领。
#[task(max_input = 128, max_result = 128, name = "renamed.stable")]
impl NormalTask for StableTask {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn main() {
    assert_eq!(<RenamedTask as TaskSpec>::IDENTITY, "RenamedTask");
    assert_eq!(<StableTask as TaskSpec>::IDENTITY, "renamed.stable");
    assert!(task_runtime::__inventory::iter::<TaskDeclaration>
        .into_iter()
        .any(|declaration| declaration.identity == "renamed.stable"
            && declaration.key == task_runtime::key_of("renamed.stable")));
    assert!(task_runtime::__inventory::iter::<task_runtime::__WireShape>
        .into_iter()
        .any(|shape| shape.surface == task_runtime::__WireSurface::Task
            && shape.identity == "renamed.stable"
            && shape.shape == StableTask::__KXED_TASK_SHAPE));
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
