//! 按字面量名字引用 procedure 的入口（`Schema::bind`、`Action::run`、字段 `remote`）在构造时登记，页面注册时把一个刚构造的组件渲染一次，收集到的名字与用法一并交给启动核对，页面作者不必手写清单。

use super::ProcedureUsage;
use crate::{
    AssetCollector, ComponentBox, HtmlBuffer, LiveComponent, LiveError, MountError, RenderCtx,
    RenderSink,
};
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};

type Use = (&'static str, ProcedureUsage);

thread_local! {
    static RECORDING: RefCell<Option<Vec<Use>>> = const { RefCell::new(None) };
}

/// 只在收集期间有效，其余时候是空操作；同一个名字与用法只记一次。
pub fn record_procedure_use(name: &'static str, usage: ProcedureUsage) {
    RECORDING.with(|cell| {
        if let Some(uses) = cell.borrow_mut().as_mut() {
            if !uses.contains(&(name, usage)) {
                uses.push((name, usage));
            }
        }
    });
}

/// 入口需要为惰性构造的子结构（如 modal 表单）提前求值时，先问一句是否在收集。
pub fn is_recording_procedure_uses() -> bool {
    RECORDING.with(|cell| cell.borrow().is_some())
}

/// 渲染 panic 时还原外层收集器，否则本线程后续的构造会一直往残留的收集器里追加。
struct Restore(Option<Option<Vec<Use>>>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            RECORDING.with(|cell| *cell.borrow_mut() = previous);
        }
    }
}

fn collect<R>(run: impl FnOnce() -> R) -> (R, Vec<Use>) {
    let mut restore = Restore(Some(
        RECORDING.with(|cell| cell.borrow_mut().replace(Vec::new())),
    ));
    let value = run();
    let previous = restore.0.take().flatten();
    let uses = RECORDING
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    (value, uses)
}

/// 构造一个组件并按初始状态渲染一次，返回构造与渲染时登记的用法，再并上组件自己声明的 `procedure_uses()`。
/// 只有 mount 之后才出现的分支渲染不到，由页面在 `procedure_uses()` 里补。
pub fn probe_page_uses<C, F>(path: &str, factory: &F) -> Result<Vec<Use>, MountError>
where
    C: LiveComponent,
    F: Fn() -> C,
{
    let probed = catch_unwind(AssertUnwindSafe(|| {
        collect(|| {
            let component = ComponentBox::new(factory());
            let mut buf = HtmlBuffer::new();
            let mut assets = AssetCollector::new();
            let mut sink = RenderSink::new(&mut buf, &mut assets);
            component.render(RenderCtx::new("procedure-probe", 0), &mut sink)
        })
    }));
    let Ok((_, mut uses)) = probed else {
        return Err(MountError::Component(LiveError::internal(format!(
            "page {path} panicked while rendering a fresh component to collect its procedure uses; render must work before mount"
        ))));
    };
    for declared in C::procedure_uses() {
        if !uses.contains(&declared) {
            uses.push(declared);
        }
    }
    Ok(uses)
}
