//! 统一渲染核心：`RenderSsr`（严格 dyn-compatible）、`RenderSink`、`CompiledView` 与三模式 `EvalMode`。

use crate::assets::{Asset, AssetCollector, Assets};
use crate::block::{
    BlockSnapshot, DynamicSlot, KeyedItemSnapshot, ListKey, SnapshotRenderOp, WireTemplateId,
};
use crate::buffer::{AttrBag, AttrStr, HtmlBuffer, PreEscaped};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt::Display;
use std::rc::Rc;
use std::sync::Arc;

/// 客户端回传的 DOM 交互事件载荷。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub name: String,
    pub value: Option<String>,
    pub payload: serde_json::Value,
}

impl Event {
    pub fn click() -> Self {
        Self {
            name: "click".to_owned(),
            value: None,
            payload: serde_json::Value::Null,
        }
    }

    pub fn input(value: impl Into<String>) -> Self {
        Self {
            name: "input".to_owned(),
            value: Some(value.into()),
            payload: serde_json::Value::Null,
        }
    }
}

/// 零分配事件作用域哈希构造器（FNV-1a 64 位）。
#[derive(Clone, Copy, Debug)]
pub struct ScopeHasher(u64);

impl ScopeHasher {
    #[inline]
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }

    #[inline]
    pub fn write_u64_key(&mut self, value: u64) {
        self.write_bytes(b"U");
        self.write_bytes(&value.to_le_bytes());
    }

    #[inline]
    pub fn write_i64_key(&mut self, value: i64) {
        self.write_bytes(b"I");
        self.write_bytes(&value.to_le_bytes());
    }

    #[inline]
    pub fn write_str_key(&mut self, value: &str) {
        self.write_bytes(b"S");
        self.write_bytes(&(value.len() as u64).to_le_bytes());
        self.write_bytes(value.as_bytes());
    }

    #[inline]
    pub fn write_list_key(&mut self, key: &ListKey) {
        match key {
            ListKey::UInt(v) => self.write_u64_key(*v),
            ListKey::Int(v) => self.write_i64_key(*v),
            ListKey::Str(s) => self.write_str_key(s),
        }
    }

    #[inline]
    const fn finish(self) -> u64 {
        self.0
    }
}

/// 零堆分配事件作用域指纹：区分 `@for` 多行与多子组件实例的同模板事件处理器。
///
/// 根作用域下 `handler_id(local_id)` 原样返回 `local_id`（`0, 1, 2, ...`）；
/// 进入 `@for` 行或子组件后返回高位标记的确定性 `u32`（`0x8000_0000..=u32::MAX`），
/// 跨插入、重排、删除与重新挂载保持稳定且与根作用域永不冲突。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventScope {
    hash: u64,
    scoped: bool,
}

impl Default for EventScope {
    #[inline]
    fn default() -> Self {
        Self::ROOT
    }
}

impl EventScope {
    pub const ROOT: Self = Self {
        hash: 0xcbf2_9ce4_8422_2325,
        scoped: false,
    };

    #[inline]
    pub fn enter_keyed<K: RenderKey + ?Sized>(self, slot_id: u32, key: &K) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.write_bytes(b"K:");
        h.write_bytes(&slot_id.to_le_bytes());
        key.hash_into_scope(&mut h);
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_keyed_list_key(self, slot_id: u32, key: &ListKey) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.write_bytes(b"K:");
        h.write_bytes(&slot_id.to_le_bytes());
        h.write_list_key(key);
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_component(self, slot_id: u32) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.write_bytes(b"C:");
        h.write_bytes(&slot_id.to_le_bytes());
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub const fn handler_id(self, local_id: u32) -> u32 {
        if !self.scoped {
            return local_id;
        }
        let mut x = self.hash ^ (local_id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        ((x as u32) ^ ((x >> 32) as u32)) | 0x8000_0000
    }
}

/// 渲染汇集器：聚合共享 `HtmlBuffer` 与去重 `AssetCollector`，使整个组件树与插件边界共享同一输出缓冲。
pub struct RenderSink<'a> {
    pub buf: &'a mut HtmlBuffer,
    pub assets: &'a mut AssetCollector,
    pub emit_anchors: bool,
    rcdata_depth: u16,
    event_scope: EventScope,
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
        }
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

    /// 当前是否位于 RCDATA / RawText 元素（`<textarea>`/`<title>`/`<style>`/`<script>`）上下文内。
    #[inline]
    pub fn in_rcdata(&self) -> bool {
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

    /// 条件写入水合锚点注释（在 `in_rcdata()` 或 `emit_anchors == false` 时自动抑制）。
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

/// 核心 SSR 渲染 trait（严格保持 dyn-compatible，确保 `&dyn RenderSsr` 与 `Box<dyn RenderSsr>` 插件边界零摩擦）。
pub trait RenderSsr {
    fn render_to(&self, sink: &mut RenderSink<'_>);

    /// 将当前节点转换为 `DynamicSlot`（整数零堆分配，纯文本原样存储，其余回退至预转义 HTML 片段）。
    fn to_dynamic_slot(&self) -> DynamicSlot {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        self.render_to(&mut sink);
        DynamicSlot::RawHtml(buf.into_string())
    }
}

/// `RenderSsr` 便捷扩展方法（分离至独立 trait 以保持 `RenderSsr` 对象安全）。
pub trait RenderSsrExt: RenderSsr {
    fn render_to_string(&self) -> String {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        self.render_to(&mut sink);
        buf.into_string()
    }

    fn render_with_assets(&self) -> (String, Assets) {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        self.render_to(&mut sink);
        (buf.into_string(), assets.finish())
    }

    fn render_to_clean_string(&self) -> String {
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::ssr_clean(&mut buf, &mut assets);
        self.render_to(&mut sink);
        buf.into_string()
    }
}

impl<T: RenderSsr + ?Sized> RenderSsrExt for T {}

/// 借用态动态视图（热循环插件扩展推荐，0 堆分配）。
pub type DynView<'a> = &'a dyn RenderSsr;

/// 装箱动态视图（页面/区块级 Hook 插件推荐）。
pub type BoxView<'a> = Box<dyn RenderSsr + 'a>;

impl RenderSsr for &str {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text((*self).to_owned())
    }
}

impl RenderSsr for String {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.clone())
    }
}

impl RenderSsr for u64 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(*self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::UIntText(*self)
    }
}

impl RenderSsr for i64 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(*self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::IntText(*self)
    }
}

impl RenderSsr for usize {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_usize(*self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::UIntText(*self as u64)
    }
}

impl RenderSsr for i32 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(i64::from(*self));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::IntText(i64::from(*self))
    }
}

impl RenderSsr for u32 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(u64::from(*self));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::UIntText(u64::from(*self))
    }
}

impl RenderSsr for bool {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_static(if *self { "true" } else { "false" });
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(if *self {
            "true".to_owned()
        } else {
            "false".to_owned()
        })
    }
}

impl RenderSsr for u8 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(u64::from(*self));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::UIntText(u64::from(*self))
    }
}

impl RenderSsr for u16 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(u64::from(*self));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::UIntText(u64::from(*self))
    }
}

impl RenderSsr for i8 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(i64::from(*self));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::IntText(i64::from(*self))
    }
}

impl RenderSsr for i16 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(i64::from(*self));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::IntText(i64::from(*self))
    }
}

impl RenderSsr for isize {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(*self as i64);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::IntText(*self as i64)
    }
}

impl RenderSsr for f32 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.to_string())
    }
}

impl RenderSsr for f64 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.to_string())
    }
}

impl RenderSsr for char {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        let mut buf = [0u8; 4];
        sink.buf.push_escaped(self.encode_utf8(&mut buf));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.to_string())
    }
}

impl RenderSsr for () {
    #[inline]
    fn render_to(&self, _sink: &mut RenderSink<'_>) {}

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(String::new())
    }
}

impl RenderSsr for u128 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.to_string())
    }
}

impl RenderSsr for i128 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.to_string())
    }
}

impl RenderSsr for Cow<'_, str> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self.as_ref());
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.as_ref().to_owned())
    }
}

impl<T: AsRef<str>> RenderSsr for PreEscaped<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw(self.as_str());
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::RawHtml(self.as_str().to_owned())
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for &T {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        (**self).to_dynamic_slot()
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for Box<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        (**self).to_dynamic_slot()
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for Arc<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        (**self).to_dynamic_slot()
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for Rc<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        (**self).to_dynamic_slot()
    }
}

impl<T: RenderSsr> RenderSsr for [T] {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        for item in self {
            item.render_to(sink);
        }
    }
}

impl<T: RenderSsr> RenderSsr for Option<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        if let Some(inner) = self {
            inner.render_to(sink);
        }
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        match self {
            Some(inner) => inner.to_dynamic_slot(),
            None => DynamicSlot::Text(String::new()),
        }
    }
}

impl<T: RenderSsr> RenderSsr for Vec<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        for item in self {
            item.render_to(sink);
        }
    }
}

/// 惰性闭包视图包装器（零中间分配）。
pub struct Lazy<F>(pub F);

impl<F: Fn(&mut RenderSink<'_>)> Lazy<F> {
    #[inline]
    pub fn new(f: F) -> Self {
        Self(f)
    }
}

impl<F: Fn(&mut RenderSink<'_>)> RenderSsr for Lazy<F> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (self.0)(sink);
    }
}

/// 统一 `view!` 宏生成代码的四态执行模式（覆盖 SSR、BlockSnapshot、按槽求值与事件派发）。
pub enum EvalMode<'a, 'b> {
    Ssr(&'a mut RenderSink<'b>),
    Snapshot(&'a mut BlockSnapshot),
    EvalSlot {
        slot_id: u32,
        out: &'a mut Option<DynamicSlot>,
    },
    DispatchEvent {
        handler_id: u32,
        event: &'a Event,
        scope: EventScope,
        dispatched: &'a mut bool,
    },
}

/// 统一视图 trait（由 `view!` 宏生成的 `CompiledView` 实现）。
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
        let _ = self.dispatch_event_handled(handler_id, event);
    }

    /// 精确派发事件并返回是否命中有效处理器（失效/已删除行的事件返回 `false` 且执行零次）。
    fn dispatch_event_handled(&self, handler_id: u32, event: &Event) -> bool {
        let mut dispatched = false;
        self.eval(EvalMode::DispatchEvent {
            handler_id,
            event,
            scope: EventScope::ROOT,
            dispatched: &mut dispatched,
        });
        dispatched
    }
}

/// `view!` 过程宏展开后的统一编译视图载体。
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
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (self.runner)(EvalMode::Ssr(sink));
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

    #[inline]
    fn eval(&self, mode: EvalMode<'_, '_>) {
        (self.runner)(mode);
    }
}

/// 属性展开适配器（供 `view!` 宏处理 `..attrs`，同时支持 `AttrBag`、`&AttrBag`、`Option<AttrBag>` 与 `Option<&AttrBag>`）。
pub trait RenderAttrs {
    fn write_attrs_to(&self, buf: &mut HtmlBuffer);
    fn to_attr_bag(&self) -> AttrBag;
}

impl RenderAttrs for AttrBag {
    #[inline]
    fn write_attrs_to(&self, buf: &mut HtmlBuffer) {
        self.write_to(buf);
    }

    #[inline]
    fn to_attr_bag(&self) -> AttrBag {
        self.clone()
    }
}

impl<T: RenderAttrs + ?Sized> RenderAttrs for &T {
    #[inline]
    fn write_attrs_to(&self, buf: &mut HtmlBuffer) {
        (**self).write_attrs_to(buf);
    }

    #[inline]
    fn to_attr_bag(&self) -> AttrBag {
        (**self).to_attr_bag()
    }
}

impl<T: RenderAttrs> RenderAttrs for Option<T> {
    #[inline]
    fn write_attrs_to(&self, buf: &mut HtmlBuffer) {
        if let Some(inner) = self {
            inner.write_attrs_to(buf);
        }
    }

    #[inline]
    fn to_attr_bag(&self) -> AttrBag {
        match self {
            Some(inner) => inner.to_attr_bag(),
            None => AttrBag::new(),
        }
    }
}

/// 可选属性值归一化 trait（供 `view!` 宏处理 `attr=expr` 与 `attr=Option<T>`，按借用求值避免在 `Fn` 闭包内发生 move）。
pub trait IntoOptionalAttr {
    #[allow(clippy::wrong_self_convention)]
    fn into_optional_attr(&self) -> Option<String>;

    /// 生成 `DynamicSlot`（整数零堆分配，其余回退至 `DynamicSlot::Attr`）。
    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::Attr {
            name: AttrStr::from_static(name),
            value: self.into_optional_attr(),
        }
    }
}

impl<T: IntoOptionalAttr + ?Sized> IntoOptionalAttr for &T {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        (**self).into_optional_attr()
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        (**self).to_attr_slot(name)
    }
}

impl IntoOptionalAttr for str {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_owned())
    }
}

impl IntoOptionalAttr for String {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.clone())
    }
}

impl IntoOptionalAttr for Cow<'_, str> {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.as_ref().to_owned())
    }
}

impl<T: Display> IntoOptionalAttr for Option<T> {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        self.as_ref().map(ToString::to_string)
    }
}

impl IntoOptionalAttr for u8 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrUInt {
            name: AttrStr::from_static(name),
            value: u64::from(*self),
        }
    }
}

impl IntoOptionalAttr for u16 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrUInt {
            name: AttrStr::from_static(name),
            value: u64::from(*self),
        }
    }
}

impl IntoOptionalAttr for u32 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrUInt {
            name: AttrStr::from_static(name),
            value: u64::from(*self),
        }
    }
}

impl IntoOptionalAttr for u64 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrUInt {
            name: AttrStr::from_static(name),
            value: *self,
        }
    }
}

impl IntoOptionalAttr for u128 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for usize {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrUInt {
            name: AttrStr::from_static(name),
            value: *self as u64,
        }
    }
}

impl IntoOptionalAttr for i8 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrInt {
            name: AttrStr::from_static(name),
            value: i64::from(*self),
        }
    }
}

impl IntoOptionalAttr for i16 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrInt {
            name: AttrStr::from_static(name),
            value: i64::from(*self),
        }
    }
}

impl IntoOptionalAttr for i32 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrInt {
            name: AttrStr::from_static(name),
            value: i64::from(*self),
        }
    }
}

impl IntoOptionalAttr for i64 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrInt {
            name: AttrStr::from_static(name),
            value: *self,
        }
    }
}

impl IntoOptionalAttr for i128 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for isize {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }

    #[inline]
    fn to_attr_slot(&self, name: &'static str) -> DynamicSlot {
        DynamicSlot::AttrInt {
            name: AttrStr::from_static(name),
            value: *self as i64,
        }
    }
}

impl IntoOptionalAttr for f32 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for f64 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for char {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for bool {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        if *self {
            Some(String::new())
        } else {
            None
        }
    }
}

/// 事件处理器适配器：同时支持 `move || ...` 无参闭包与 `move |ev: &Event| ...` 带参闭包。
pub trait EventHandler<Marker> {
    fn invoke(&self, event: &Event);
}

pub struct NoArgHandler;
pub struct WithEventHandler;

impl<F: Fn()> EventHandler<NoArgHandler> for F {
    #[inline]
    fn invoke(&self, _event: &Event) {
        self();
    }
}

impl<F: Fn(&Event)> EventHandler<WithEventHandler> for F {
    #[inline]
    fn invoke(&self, event: &Event) {
        self(event);
    }
}

/// 供 `view!` 宏生成的事件派发代码调用，自动适配无参或带 `&Event` 参数的处理器。
#[inline]
pub fn call_event_handler<M, H: EventHandler<M>>(handler: &H, event: &Event) {
    handler.invoke(event);
}

/// 零堆分配动态属性值直写器（替代 SSR 路径上的 `IntoOptionalAttr::into_optional_attr` 临时 `String` 分配）。
pub trait RenderAttrValue {
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer);
}

impl<T: RenderAttrValue + ?Sized> RenderAttrValue for &T {
    #[inline(always)]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        (**self).write_attr_to(name_prefix, buf);
    }
}

impl RenderAttrValue for str {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_attr_escaped(self);
        buf.push_static("\"");
    }
}

impl RenderAttrValue for String {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_attr_escaped(self);
        buf.push_static("\"");
    }
}

impl RenderAttrValue for Cow<'_, str> {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_attr_escaped(self.as_ref());
        buf.push_static("\"");
    }
}

impl<T: Display> RenderAttrValue for Option<T> {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        if let Some(val) = self {
            buf.push_static(name_prefix);
            buf.push_display_attr_escaped(val);
            buf.push_static("\"");
        }
    }
}

macro_rules! impl_render_attr_uint {
    ($($ty:ty),*) => {
        $(
            impl RenderAttrValue for $ty {
                #[inline]
                fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
                    buf.push_static(name_prefix);
                    buf.push_u64(*self as u64);
                    buf.push_static("\"");
                }
            }
        )*
    };
}

macro_rules! impl_render_attr_int {
    ($($ty:ty),*) => {
        $(
            impl RenderAttrValue for $ty {
                #[inline]
                fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
                    buf.push_static(name_prefix);
                    buf.push_i64(*self as i64);
                    buf.push_static("\"");
                }
            }
        )*
    };
}

impl_render_attr_uint!(u8, u16, u32, u64, usize);
impl_render_attr_int!(i8, i16, i32, i64, isize);

impl RenderAttrValue for u128 {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_display_attr_escaped(self);
        buf.push_static("\"");
    }
}

impl RenderAttrValue for i128 {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_display_attr_escaped(self);
        buf.push_static("\"");
    }
}

impl RenderAttrValue for f32 {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_display_attr_escaped(self);
        buf.push_static("\"");
    }
}

impl RenderAttrValue for f64 {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        buf.push_static(name_prefix);
        buf.push_display_attr_escaped(self);
        buf.push_static("\"");
    }
}

impl RenderAttrValue for char {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        let mut tmp = [0u8; 4];
        buf.push_static(name_prefix);
        buf.push_attr_escaped(self.encode_utf8(&mut tmp));
        buf.push_static("\"");
    }
}

impl RenderAttrValue for bool {
    #[inline]
    fn write_attr_to(&self, name_prefix: &'static str, buf: &mut HtmlBuffer) {
        if *self {
            buf.push_static(name_prefix);
            buf.push_static("\"");
        }
    }
}

/// 零堆分配 `@for ... key=expr` 列表键写入器（整数走 `itoa` 栈缓冲与 `ListKey::UInt/Int`，0 次堆分配）。
pub trait RenderKey {
    fn write_key_to(&self, buf: &mut HtmlBuffer);
    fn to_list_key(&self) -> ListKey;

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_list_key(&self.to_list_key());
    }
}

impl<T: RenderKey + ?Sized> RenderKey for &T {
    #[inline(always)]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        (**self).write_key_to(buf);
    }

    #[inline(always)]
    fn to_list_key(&self) -> ListKey {
        (**self).to_list_key()
    }

    #[inline(always)]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        (**self).hash_into_scope(hasher);
    }
}

macro_rules! impl_render_key_uint {
    ($($ty:ty),*) => {
        $(
            impl RenderKey for $ty {
                #[inline(always)]
                fn write_key_to(&self, buf: &mut HtmlBuffer) {
                    buf.push_u64(*self as u64);
                }

                #[inline(always)]
                fn to_list_key(&self) -> ListKey {
                    ListKey::UInt(*self as u64)
                }

                #[inline(always)]
                fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
                    hasher.write_u64_key(*self as u64);
                }
            }
        )*
    };
}

macro_rules! impl_render_key_int {
    ($($ty:ty),*) => {
        $(
            impl RenderKey for $ty {
                #[inline(always)]
                fn write_key_to(&self, buf: &mut HtmlBuffer) {
                    buf.push_i64(*self as i64);
                }

                #[inline(always)]
                fn to_list_key(&self) -> ListKey {
                    ListKey::Int(*self as i64)
                }

                #[inline(always)]
                fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
                    hasher.write_i64_key(*self as i64);
                }
            }
        )*
    };
}

impl_render_key_uint!(u8, u16, u32, u64, usize);
impl_render_key_int!(i8, i16, i32, i64, isize);

impl RenderKey for str {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_escaped(self);
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.to_owned())
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_str_key(self);
    }
}

impl RenderKey for String {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_escaped(self);
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.clone())
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_str_key(self);
    }
}

impl RenderKey for Cow<'_, str> {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_escaped(self.as_ref());
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.as_ref().to_owned())
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_str_key(self.as_ref());
    }
}

impl RenderKey for char {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        let mut tmp = [0u8; 4];
        buf.push_escaped(self.encode_utf8(&mut tmp));
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.to_string())
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        let mut tmp = [0u8; 4];
        hasher.write_str_key(self.encode_utf8(&mut tmp));
    }
}

impl RenderKey for bool {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_static(if *self { "true" } else { "false" });
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::UInt(u64::from(*self))
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_u64_key(u64::from(*self));
    }
}

/// 供 `view!` 宏实现 $O(n)$ 线性单份展开的内部统一槽位分发操作。
#[doc(hidden)]
pub enum SlotOp<'a, 'b> {
    Ssr(&'a mut RenderSink<'b>),
    Snapshot(&'a mut BlockSnapshot),
    EvalSlot(&'a mut Option<DynamicSlot>),
    DispatchEvent {
        handler_id: u32,
        event: &'a Event,
        scope: EventScope,
        dispatched: &'a mut bool,
    },
}

#[doc(hidden)]
#[inline]
pub fn apply_branch_op<V: View>(view: &V, branch_id: u32, op: SlotOp<'_, '_>) {
    match op {
        SlotOp::Ssr(sink) => view.render_to(sink),
        SlotOp::Snapshot(snap) => {
            snap.push_slot(DynamicSlot::Branch {
                branch_id,
                html: String::new(),
                inner: Some(Box::new(view.snapshot())),
            });
        }
        SlotOp::EvalSlot(out) => {
            *out = Some(DynamicSlot::Branch {
                branch_id,
                html: String::new(),
                inner: Some(Box::new(view.snapshot())),
            });
        }
        SlotOp::DispatchEvent {
            handler_id,
            event,
            scope,
            dispatched,
        } => {
            if !*dispatched {
                view.eval(EvalMode::DispatchEvent {
                    handler_id,
                    event,
                    scope,
                    dispatched,
                });
            }
        }
    }
}

#[doc(hidden)]
#[inline]
pub fn apply_empty_branch_op(op: SlotOp<'_, '_>) {
    match op {
        SlotOp::Ssr(_) | SlotOp::DispatchEvent { .. } => {}
        SlotOp::Snapshot(snap) => {
            snap.push_slot(DynamicSlot::Branch {
                branch_id: 0,
                html: String::new(),
                inner: None,
            });
        }
        SlotOp::EvalSlot(out) => {
            *out = Some(DynamicSlot::Branch {
                branch_id: 0,
                html: String::new(),
                inner: None,
            });
        }
    }
}

#[doc(hidden)]
#[inline]
pub fn apply_component_op<V: View>(comp: &V, slot_id: u32, op: SlotOp<'_, '_>) {
    match op {
        SlotOp::Ssr(sink) => {
            let child_scope = sink.event_scope().enter_component(slot_id);
            sink.with_event_scope(child_scope, |sink| comp.render_to(sink));
        }
        SlotOp::Snapshot(snap) => {
            snap.push_slot(DynamicSlot::Component {
                html: String::new(),
                inner: Box::new(comp.snapshot()),
            });
        }
        SlotOp::EvalSlot(out) => {
            *out = Some(DynamicSlot::Component {
                html: String::new(),
                inner: Box::new(comp.snapshot()),
            });
        }
        SlotOp::DispatchEvent {
            handler_id,
            event,
            scope,
            dispatched,
        } => {
            if !*dispatched {
                let child_scope = scope.enter_component(slot_id);
                comp.eval(EvalMode::DispatchEvent {
                    handler_id,
                    event,
                    scope: child_scope,
                    dispatched,
                });
            }
        }
    }
}

/// 供 `view!` 宏 `@for` 单份线性展开使用的零分配循环状态机。
#[doc(hidden)]
pub enum KeyedSlotState<'a, 'b> {
    Ssr {
        sink: &'a mut RenderSink<'b>,
        slot_id: u32,
    },
    Snapshot {
        target: &'a mut BlockSnapshot,
        items: Vec<KeyedItemSnapshot>,
    },
    EvalSlot {
        out: &'a mut Option<DynamicSlot>,
        items: Vec<KeyedItemSnapshot>,
    },
    DispatchEvent {
        handler_id: u32,
        event: &'a Event,
        scope: EventScope,
        dispatched: &'a mut bool,
        slot_id: u32,
    },
}

impl<'a, 'b> KeyedSlotState<'a, 'b> {
    #[inline(always)]
    pub fn new(op: SlotOp<'a, 'b>, cap_hint: usize, slot_id: u32) -> Self {
        match op {
            SlotOp::Ssr(sink) => Self::Ssr { sink, slot_id },
            SlotOp::Snapshot(target) => Self::Snapshot {
                target,
                items: Vec::with_capacity(cap_hint),
            },
            SlotOp::EvalSlot(out) => Self::EvalSlot {
                out,
                items: Vec::with_capacity(cap_hint),
            },
            SlotOp::DispatchEvent {
                handler_id,
                event,
                scope,
                dispatched,
            } => Self::DispatchEvent {
                handler_id,
                event,
                scope,
                dispatched,
                slot_id,
            },
        }
    }

    #[inline(always)]
    pub fn visit<K: RenderKey + ?Sized, V: View>(
        &mut self,
        key: &K,
        item: &V,
        emit_anchors: bool,
    ) {
        match self {
            Self::Ssr { sink, slot_id } => {
                let child_scope = sink.event_scope().enter_keyed(*slot_id, key);
                sink.with_event_scope(child_scope, |sink| {
                    if emit_anchors && sink.should_emit_anchors() {
                        sink.buf.push_static("<!--kx:k:");
                        key.write_key_to(sink.buf);
                        sink.buf.push_static("-->");
                        item.render_to(sink);
                        sink.buf.push_static("<!--/kx:k:");
                        key.write_key_to(sink.buf);
                        sink.buf.push_static("-->");
                    } else {
                        item.render_to(sink);
                    }
                });
            }
            Self::Snapshot { items, .. } | Self::EvalSlot { items, .. } => {
                items.push(KeyedItemSnapshot {
                    key: key.to_list_key(),
                    html: String::new(),
                    snapshot: item.snapshot(),
                });
            }
            Self::DispatchEvent {
                handler_id,
                event,
                scope,
                dispatched,
                slot_id,
            } => {
                if !**dispatched {
                    let child_scope = scope.enter_keyed(*slot_id, key);
                    item.eval(EvalMode::DispatchEvent {
                        handler_id: *handler_id,
                        event,
                        scope: child_scope,
                        dispatched,
                    });
                }
            }
        }
    }

    #[inline(always)]
    pub fn finish(self) {
        match self {
            Self::Ssr { .. } | Self::DispatchEvent { .. } => {}
            Self::Snapshot { target, items } => {
                target.push_slot(DynamicSlot::KeyedList(items));
            }
            Self::EvalSlot { out, items } => {
                *out = Some(DynamicSlot::KeyedList(items));
            }
        }
    }
}

#[doc(hidden)]
#[inline]
pub fn set_snapshot_layout(
    snap: &mut BlockSnapshot,
    statics: &'static [&'static str],
    render_ops: &'static [SnapshotRenderOp],
) {
    snap.set_layout(statics, render_ops);
}
