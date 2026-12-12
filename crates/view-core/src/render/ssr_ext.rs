use super::sink::RenderSink;
use super::ssr::RenderSsr;
use crate::block::DynamicSlot;
use crate::buffer::PreEscaped;
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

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
