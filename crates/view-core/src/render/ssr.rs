use super::sink::RenderSink;
use crate::assets::{AssetCollector, Assets};
use crate::block::DynamicSlot;
use crate::buffer::HtmlBuffer;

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
    #[inline(always)]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text((*self).to_owned())
    }
}

impl RenderSsr for String {
    #[inline(always)]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.clone())
    }
}

impl RenderSsr for u64 {
    #[inline(always)]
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
