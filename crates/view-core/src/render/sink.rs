use super::event::{emit_event_id_for_path, EventPathSegment, EventRegistry, EventScope};
use super::key::RenderKey;
use super::ssr::RenderSsr;
use crate::assets::{Asset, AssetCollector, Assets};
use crate::buffer::HtmlBuffer;
use smallvec::SmallVec;

/// 渲染汇集器：聚合共享 `HtmlBuffer` 与去重 `AssetCollector`，使整个组件树与插件边界共享同一输出缓冲。
pub struct RenderSink<'a> {
    pub buf: &'a mut HtmlBuffer,
    pub assets: &'a mut AssetCollector,
    pub emit_anchors: bool,
    rcdata_depth: u16,
    event_scope: EventScope,
    event_registry: Option<&'a mut EventRegistry>,
    event_path: SmallVec<[EventPathSegment; 4]>,
}

impl<'a> RenderSink<'a> {
    #[inline]
    pub fn new(buf: &'a mut HtmlBuffer, assets: &'a mut AssetCollector) -> Self {
        Self {
            buf,
            assets,
            emit_anchors: true,
            rcdata_depth: 0,
            event_scope: EventScope::ROOT,
            event_registry: None,
            event_path: SmallVec::new(),
        }
    }

    /// 纯 SSR 无水合锚点输出模式（自动抑制所有 `<!--kx:*-->` 注释输出）。
    #[inline]
    pub fn ssr_clean(buf: &'a mut HtmlBuffer, assets: &'a mut AssetCollector) -> Self {
        Self {
            buf,
            assets,
            emit_anchors: false,
            rcdata_depth: 0,
            event_scope: EventScope::ROOT,
            event_registry: None,
            event_path: SmallVec::new(),
        }
    }

    /// 绑定页级无碰撞事件注册表（渲染期自动为每个事件处理器登记唯一 `u32` ID）。
    #[inline]
    pub fn with_event_registry(mut self, registry: &'a mut EventRegistry) -> Self {
        self.event_registry = Some(registry);
        self
    }

    /// 产出当前完整路径下事件处理器的唯一 ID（绑定 `EventRegistry` 优先登记，否则走无碰撞路径驻留表）。
    #[inline]
    pub fn emit_event_handler_id(&mut self, local_id: u32) -> u32 {
        emit_event_id_for_path(
            &self.event_path,
            local_id,
            self.event_registry.as_deref_mut(),
        )
    }

    /// 当前事件作用域指纹。
    #[inline]
    pub fn event_scope(&self) -> EventScope {
        self.event_scope
    }

    /// 在指定事件作用域内渲染子节点；即使发生 panic 也能通过 RAII 恢复原作用域。
    #[inline]
    pub fn with_event_scope<R>(&mut self, scope: EventScope, f: impl FnOnce(&mut Self) -> R) -> R {
        struct ScopeGuard<'s, 'a> {
            sink: &'s mut RenderSink<'a>,
            prev: EventScope,
        }
        impl Drop for ScopeGuard<'_, '_> {
            #[inline]
            fn drop(&mut self) {
                self.sink.event_scope = self.prev;
            }
        }
        let prev = self.event_scope;
        self.event_scope = scope;
        let guard = ScopeGuard { sink: self, prev };
        f(guard.sink)
    }

    #[inline]
    fn with_path_segment<R>(&mut self, seg: EventPathSegment, f: impl FnOnce(&mut Self) -> R) -> R {
        struct PathGuard<'s, 'a>(&'s mut RenderSink<'a>);
        impl Drop for PathGuard<'_, '_> {
            #[inline]
            fn drop(&mut self) {
                self.0.event_path.pop();
            }
        }
        self.event_path.push(seg);
        let guard = PathGuard(self);
        f(guard.0)
    }

    #[inline]
    pub fn with_branch_scope<R>(
        &mut self,
        slot_id: u32,
        branch_id: u32,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_path_segment(EventPathSegment::Branch { slot_id, branch_id }, f)
    }

    #[inline]
    pub fn with_component_scope<R>(&mut self, slot_id: u32, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_path_segment(EventPathSegment::Component { slot_id }, f)
    }

    #[inline]
    pub fn with_dynamic_scope<R>(&mut self, slot_id: u32, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_path_segment(EventPathSegment::Dynamic { slot_id }, f)
    }

    #[inline]
    pub fn with_keyed_scope<K: RenderKey + ?Sized, R>(
        &mut self,
        slot_id: u32,
        key: &K,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let seg = EventPathSegment::Keyed {
            slot_id,
            key: key.to_list_key(),
        };
        self.with_path_segment(seg, f)
    }

    /// 当前是否位于 RCDATA / RawText 元素（`<textarea>`/`<title>`/`<style>`/`<script>`）上下文内。
    #[inline]
    pub fn is_in_rcdata(&self) -> bool {
        self.rcdata_depth > 0
    }

    /// 当前是否允许输出 `<!--kx:*-->` 水合锚点注释。
    #[inline]
    pub fn should_emit_anchors(&self) -> bool {
        self.emit_anchors && self.rcdata_depth == 0
    }

    /// 进入 RCDATA / RawText 元素上下文渲染子节点；即使发生 panic 也能通过 RAII 正确恢复深度。
    #[inline]
    pub fn with_rcdata<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        struct RcdataGuard<'s, 'a>(&'s mut RenderSink<'a>);
        impl Drop for RcdataGuard<'_, '_> {
            #[inline]
            fn drop(&mut self) {
                self.0.rcdata_depth = self.0.rcdata_depth.saturating_sub(1);
            }
        }
        self.rcdata_depth = self.rcdata_depth.saturating_add(1);
        let guard = RcdataGuard(self);
        f(guard.0)
    }

    /// 条件写入水合锚点注释（在 `is_in_rcdata()` 或 `emit_anchors == false` 时自动抑制）。
    #[inline(always)]
    pub fn push_anchor(&mut self, anchor: &'static str) {
        if self.should_emit_anchors() {
            self.buf.push_static(anchor);
        }
    }

    #[inline]
    pub fn push_asset(&mut self, asset: Asset) {
        self.assets.push(asset);
    }

    #[inline]
    pub fn merge_assets(&mut self, assets: &Assets) {
        for asset in assets.items() {
            self.assets.push(asset.clone());
        }
    }

    #[inline]
    pub fn render(&mut self, view: impl RenderSsr) {
        view.render_to(self);
    }
}
