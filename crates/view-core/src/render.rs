//! 统一渲染核心：`RenderSsr`（严格 dyn-compatible）、`RenderSink`、`CompiledView` 与三模式 `EvalMode`。

use crate::assets::{Asset, AssetCollector, Assets};
use crate::block::{BlockSnapshot, DynamicSlot, WireTemplateId};
use crate::buffer::{AttrBag, HtmlBuffer, PreEscaped};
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

/// 渲染汇集器：聚合共享 `HtmlBuffer` 与去重 `AssetCollector`，使整个组件树与插件边界共享同一输出缓冲。
pub struct RenderSink<'a> {
    pub buf: &'a mut HtmlBuffer,
    pub assets: &'a mut AssetCollector,
}

impl<'a> RenderSink<'a> {
    #[inline]
    pub fn new(buf: &'a mut HtmlBuffer, assets: &'a mut AssetCollector) -> Self {
        Self { buf, assets }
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
}

impl RenderSsr for String {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self);
    }
}

impl RenderSsr for u64 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(*self);
    }
}

impl RenderSsr for i64 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(*self);
    }
}

impl RenderSsr for usize {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_usize(*self);
    }
}

impl RenderSsr for i32 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(i64::from(*self));
    }
}

impl RenderSsr for u32 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(u64::from(*self));
    }
}

impl RenderSsr for bool {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_static(if *self { "true" } else { "false" });
    }
}

impl RenderSsr for u8 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(u64::from(*self));
    }
}

impl RenderSsr for u16 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_u64(u64::from(*self));
    }
}

impl RenderSsr for i8 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(i64::from(*self));
    }
}

impl RenderSsr for i16 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(i64::from(*self));
    }
}

impl RenderSsr for isize {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_i64(*self as i64);
    }
}

impl RenderSsr for f32 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }
}

impl RenderSsr for f64 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }
}

impl RenderSsr for char {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        let mut buf = [0u8; 4];
        sink.buf.push_escaped(self.encode_utf8(&mut buf));
    }
}

impl RenderSsr for () {
    #[inline]
    fn render_to(&self, _sink: &mut RenderSink<'_>) {}
}

impl RenderSsr for u128 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }
}

impl RenderSsr for i128 {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_display_escaped(self);
    }
}

impl RenderSsr for Cow<'_, str> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self.as_ref());
    }
}

impl<T: AsRef<str>> RenderSsr for PreEscaped<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw(self.as_str());
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for &T {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for Box<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for Arc<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
    }
}

impl<T: RenderSsr + ?Sized> RenderSsr for Rc<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        (**self).render_to(sink);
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
        self.eval(EvalMode::DispatchEvent { handler_id, event });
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
}

impl<T: IntoOptionalAttr + ?Sized> IntoOptionalAttr for &T {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        (**self).into_optional_attr()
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
}

impl IntoOptionalAttr for u16 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for u32 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for u64 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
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
}

impl IntoOptionalAttr for i8 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for i16 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for i32 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoOptionalAttr for i64 {
    #[inline]
    fn into_optional_attr(&self) -> Option<String> {
        Some(self.to_string())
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
