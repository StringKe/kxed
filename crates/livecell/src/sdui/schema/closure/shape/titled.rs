//! 表单顶层有几个带标题的区块，交给同一次渲染里外层的表单外壳：两个及以上时各自成块，保存栏贴底。标题与显隐都是闭包，要等渲染时才知道，因此与向导的位置一样走 thread-local。
//! 判定与 `web/src/runtime/ui/route-skeleton.ts` 的 `splits` 相同，占位才与实页同形。`Repeater::section_items` 由 `super::record` 记成两个分节，只有一条也算多区块。

use super::{Block, ClosureCtx};
use crate::sdui::schema::{Surface, nested::suppress_side_effects};
use std::cell::RefCell;

struct Observed {
    scope: String,
    /// 外面有几层不是栅格的容器；只有 0 层时的区块算表单顶层。
    depth: usize,
    titled: usize,
}

thread_local! {
    static OBSERVED: RefCell<Option<Observed>> = const { RefCell::new(None) };
}

/// 运行 `render` 并数出 `scope` 这一层里带标题的顶层区块。嵌套调用各自独立，Repeater 条目与弹窗在自己的 scope 下，不计入。
pub(crate) fn observe_titled_blocks<R>(scope: &str, render: impl FnOnce() -> R) -> (R, usize) {
    let observed = Observed {
        scope: scope.to_owned(),
        depth: 0,
        titled: 0,
    };
    let restore = Restore(OBSERVED.with(|cell| cell.replace(Some(observed))));
    let rendered = render();
    let titled = OBSERVED.with(|cell| cell.borrow().as_ref().map_or(0, |seen| seen.titled));
    drop(restore);
    (rendered, titled)
}

/// drop 时还原外层观察者，渲染 panic 时也一样。
struct Restore(Option<Observed>);

impl Drop for Restore {
    fn drop(&mut self) {
        let outer = self.0.take();
        OBSERVED.with(|cell| cell.replace(outer));
    }
}

/// 正在渲染的一层容器，落下时退回上一层。
pub(super) struct Level(bool);

impl Drop for Level {
    fn drop(&mut self) {
        if self.0 {
            OBSERVED.with(|cell| {
                if let Some(seen) = cell.borrow_mut().as_mut() {
                    seen.depth -= 1;
                }
            });
        }
    }
}

/// 表单渲染前先走一遍收集渲染取字段的默认值，表单里的链接也会推导别的表单的占位形状；这两种都不出 HTML，不计数。
pub(super) fn enter(ctx: &ClosureCtx<'_>, block: Block, look: (Surface, bool)) -> Level {
    if suppress_side_effects(ctx) {
        return Level(false);
    }
    OBSERVED.with(|cell| {
        let mut observed = cell.borrow_mut();
        let Some(seen) = observed.as_mut().filter(|seen| seen.scope == ctx.scope) else {
            return Level(false);
        };
        if seen.depth == 0 && has_title_band(block, look) {
            seen.titled += 1;
        }
        let nests = !matches!(block, Block::Grid);
        seen.depth += usize::from(nests);
        Level(nests)
    })
}

/// 自己画标题带的区块。页签条占标题带的位置，紧凑页签是字段里的切换，不算。
const fn has_title_band(block: Block, (surface, compact): (Surface, bool)) -> bool {
    let framed = matches!(surface, Surface::Auto | Surface::Card);
    let titled = match block {
        Block::Section | Block::Folded | Block::Fieldset => true,
        Block::Tabs(_) => !compact,
        _ => false,
    };
    framed && titled
}
