use crate::buffer::HtmlBuffer;
use std::borrow::Cow;
use std::fmt::Display;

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
