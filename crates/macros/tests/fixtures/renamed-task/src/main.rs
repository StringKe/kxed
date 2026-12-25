use serde::{Deserialize, Serialize};
use task_runtime::task::{self as t, NormalTask, TaskCtx, TaskRegistration, TaskSpec, task};

#[derive(Serialize, Deserialize)]
struct RenamedTask(u32);

#[task(max_input = 128, max_result = 128)]
impl NormalTask for RenamedTask {
    async fn run(self, _: &TaskCtx) -> Result<u32, t::__AppErr> {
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
    assert_eq!(<RenamedTask as TaskSpec>::NAME, "RenamedTask");
    assert_eq!(<StableTask as TaskSpec>::NAME, "renamed.stable");
    assert!(
        t::__inventory::iter::<TaskRegistration>
            .into_iter()
            .any(|declaration| declaration.name == "renamed.stable"
                && declaration.key == t::key_of("renamed.stable"))
    );
    assert!(
        t::__inventory::iter::<t::__WireShape>
            .into_iter()
            .any(|shape| shape.surface == t::__WireSurface::Task
                && shape.identity == "renamed.stable"
                && shape.shape == StableTask::__KXED_TASK_SHAPE)
    );
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
