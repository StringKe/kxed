//! 向导这次渲染停在哪一步，交给同一次渲染里外层的表单外壳。当前步要等渲染时按校验夹回才知道，外壳拿不到组件实例，因此与 rendered collections 一样走 thread-local。

use std::cell::Cell;

/// 一次渲染里向导展示的步骤，从 0 起算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WizardPosition {
    pub step: usize,
    pub last: usize,
}

impl WizardPosition {
    /// 展示的是最后一步。提交键只在这一步出现。
    pub fn is_last(&self) -> bool {
        self.step >= self.last
    }
}

thread_local! {
    static OBSERVED: Cell<Option<Option<WizardPosition>>> = const { Cell::new(None) };
}

/// 运行 `render` 并取回其中最后渲染的向导位置；没有向导时为 `None`。嵌套调用各自独立。
pub fn observe_wizard<R>(render: impl FnOnce() -> R) -> (R, Option<WizardPosition>) {
    let outer = OBSERVED.with(|cell| cell.replace(Some(None)));
    let restore = Restore(Some(outer));
    let rendered = render();
    let position = OBSERVED.with(Cell::get).flatten();
    drop(restore);
    (rendered, position)
}

pub(super) fn report(position: WizardPosition) {
    OBSERVED.with(|cell| {
        if cell.get().is_some() {
            cell.set(Some(Some(position)));
        }
    });
}

/// drop 时还原外层观察者，渲染 panic 时也一样。
struct Restore(Option<Option<Option<WizardPosition>>>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(outer) = self.0.take() {
            OBSERVED.with(|cell| cell.set(outer));
        }
    }
}
