use super::event::{
    lookup_event_path, DispatchOutcome, Event, EventPath, EventPathSegment, EventRegistry, ROW_TAG,
};
use super::event_scope::EventScope;
use super::sink::RenderSink;
use super::ssr::RenderSsr;
use crate::block::{BlockSnapshot, DynamicSlot, WireTemplateId};
use smallvec::SmallVec;

/// 统一 `view!` 宏生成代码的执行模式（覆盖 SSR、BlockSnapshot、按槽求值与事件派发）。
pub enum EvalMode<'a, 'b> {
    Ssr(&'a mut RenderSink<'b>),
    Snapshot(&'a mut BlockSnapshot),
    EvalSlot {
        slot_id: u32,
        out: &'a mut Option<DynamicSlot>,
    },
    CountEventMatches {
        handler_id: u32,
        scope: EventScope,
        matches: &'a mut u32,
        supported: &'a mut bool,
    },
    DispatchEvent {
        handler_id: u32,
        event: &'a Event,
        scope: EventScope,
        dispatched: &'a mut bool,
    },
    CountByPath {
        target_segments: &'a [EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &'a mut u32,
        supported: &'a mut bool,
    },
    DispatchByPath {
        target_segments: &'a [EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &'a Event,
        dispatched: &'a mut bool,
    },
}

/// 统一视图 trait（由 `view!` 宏生成的 `CompiledView` 实现）。
#[must_use = "将视图嵌入父视图或在输出端渲染"]
pub trait View: RenderSsr {
    fn template_id(&self) -> WireTemplateId;
    fn statics(&self) -> &'static [&'static str];
    fn slot_count(&self) -> u32;
    fn eval(&self, mode: EvalMode<'_, '_>);

    fn snapshot(&self) -> BlockSnapshot {
        let mut snap = BlockSnapshot::with_capacity(self.template_id(), self.slot_count() as usize);
        self.eval(EvalMode::Snapshot(&mut snap));
        snap
    }

    fn eval_slot(&self, slot_id: u32) -> Option<DynamicSlot> {
        let mut out = None;
        self.eval(EvalMode::EvalSlot {
            slot_id,
            out: &mut out,
        });
        out
    }

    fn dispatch_event(&self, handler_id: u32, event: &Event) {
        let _ = self.dispatch_event_checked(handler_id, event);
    }

    /// 精确派发事件并返回是否唯一命中有效处理器（失效、已删除或存在哈希歧义时均返回 `false` 且零调用）。
    fn dispatch_event_handled(&self, handler_id: u32, event: &Event) -> bool {
        self.dispatch_event_checked(handler_id, event) == DispatchOutcome::Handled
    }

    /// 仅唯一命中当前视图时调用处理器。失效返回 `NotFound`，重复键或指纹碰撞返回 `Ambiguous`。
    fn dispatch_event_checked(&self, handler_id: u32, event: &Event) -> DispatchOutcome {
        let path = if handler_id >= ROW_TAG {
            match lookup_event_path(handler_id) {
                Ok(path) => path,
                Err(outcome) => return outcome,
            }
        } else {
            EventPath {
                segments: SmallVec::new(),
                local_id: handler_id,
            }
        };
        let mut matches = 0u32;
        let mut path_supported = false;
        self.eval(EvalMode::CountByPath {
            target_segments: &path.segments,
            depth: 0,
            target_local_id: path.local_id,
            matches: &mut matches,
            supported: &mut path_supported,
        });
        if path_supported {
            if matches == 0 {
                return DispatchOutcome::NotFound;
            }
            if matches > 1 {
                return DispatchOutcome::Ambiguous;
            }
            let mut dispatched = false;
            self.eval(EvalMode::DispatchByPath {
                target_segments: &path.segments,
                depth: 0,
                target_local_id: path.local_id,
                event,
                dispatched: &mut dispatched,
            });
            return if dispatched {
                DispatchOutcome::Handled
            } else {
                DispatchOutcome::NotFound
            };
        }
        let mut supported = false;
        self.eval(EvalMode::CountEventMatches {
            handler_id,
            scope: EventScope::ROOT,
            matches: &mut matches,
            supported: &mut supported,
        });
        if supported {
            if matches == 0 {
                return DispatchOutcome::NotFound;
            }
            if matches > 1 {
                return DispatchOutcome::Ambiguous;
            }
        }
        let mut dispatched = false;
        self.eval(EvalMode::DispatchEvent {
            handler_id,
            event,
            scope: EventScope::ROOT,
            dispatched: &mut dispatched,
        });
        if dispatched {
            DispatchOutcome::Handled
        } else {
            DispatchOutcome::NotFound
        }
    }

    /// 跨进程交接后只接受原页面登记的 ID，拒绝进程内的指纹和未登记的根编号。
    fn dispatch_registered_event(
        &self,
        handler_id: u32,
        event: &Event,
        registry: &EventRegistry,
    ) -> DispatchOutcome {
        if registry.resolve(handler_id).is_none() {
            return DispatchOutcome::NotFound;
        }
        self.dispatch_event_in_registry(handler_id, event, registry)
    }

    /// 按页级映射派发，兼容同一进程内未绑定登记表的快照。跨进程请用 `dispatch_registered_event`。
    fn dispatch_event_in_registry(
        &self,
        handler_id: u32,
        event: &Event,
        registry: &EventRegistry,
    ) -> DispatchOutcome {
        let path = if let Some(p) = registry.resolve(handler_id) {
            p.clone()
        } else {
            match lookup_event_path(handler_id) {
                Ok(path) => path,
                Err(outcome) => return outcome,
            }
        };
        let mut matches = 0u32;
        let mut path_supported = false;
        self.eval(EvalMode::CountByPath {
            target_segments: &path.segments,
            depth: 0,
            target_local_id: path.local_id,
            matches: &mut matches,
            supported: &mut path_supported,
        });
        if path_supported {
            if matches == 0 {
                return DispatchOutcome::NotFound;
            }
            if matches > 1 {
                return DispatchOutcome::Ambiguous;
            }
        }
        let mut dispatched = false;
        self.eval(EvalMode::DispatchByPath {
            target_segments: &path.segments,
            depth: 0,
            target_local_id: path.local_id,
            event,
            dispatched: &mut dispatched,
        });
        if dispatched {
            DispatchOutcome::Handled
        } else {
            DispatchOutcome::NotFound
        }
    }
}

/// `view!` 过程宏展开后的统一编译视图载体。
#[must_use = "将视图嵌入父视图或在输出端渲染"]
pub struct CompiledView<F> {
    template_id: WireTemplateId,
    statics: &'static [&'static str],
    slot_count: u32,
    runner: F,
}

impl<F> CompiledView<F>
where
    F: Fn(EvalMode<'_, '_>),
{
    #[inline]
    pub fn new(
        template_id: WireTemplateId,
        statics: &'static [&'static str],
        slot_count: u32,
        runner: F,
    ) -> Self {
        Self {
            template_id,
            statics,
            slot_count,
            runner,
        }
    }
}

impl<F> RenderSsr for CompiledView<F>
where
    F: Fn(EvalMode<'_, '_>),
{
    #[inline(always)]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (self.runner)(EvalMode::Ssr(sink));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::DynamicView(Box::new(self.snapshot()))
    }

    #[inline(always)]
    fn may_have_events(&self) -> bool {
        true
    }

    #[inline]
    fn render_in_dynamic_slot(&self, slot_id: u32, sink: &mut RenderSink<'_>) {
        sink.with_dynamic_scope(slot_id, |sink| self.render_to(sink));
    }

    #[inline]
    fn count_event_matches_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &mut u32,
    ) {
        let mut supported = false;
        (self.runner)(EvalMode::CountByPath {
            target_segments,
            depth,
            target_local_id,
            matches,
            supported: &mut supported,
        });
    }

    #[inline]
    fn dispatch_event_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &Event,
        dispatched: &mut bool,
    ) {
        (self.runner)(EvalMode::DispatchByPath {
            target_segments,
            depth,
            target_local_id,
            event,
            dispatched,
        });
    }
}

impl<F> View for CompiledView<F>
where
    F: Fn(EvalMode<'_, '_>),
{
    #[inline]
    fn template_id(&self) -> WireTemplateId {
        self.template_id
    }

    #[inline]
    fn statics(&self) -> &'static [&'static str] {
        self.statics
    }

    #[inline]
    fn slot_count(&self) -> u32 {
        self.slot_count
    }

    #[inline(always)]
    fn eval(&self, mode: EvalMode<'_, '_>) {
        (self.runner)(mode);
    }
}
