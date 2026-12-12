//! 零 `unsafe` 共享输出缓冲区、两段式快慢路径 HTML 转义与动态属性安全校验。

mod attr;
mod escape;

pub use attr::{AttrBag, AttrStr};
pub use escape::{
    encode_comment_key_into, escape_attr_into, escape_text_into, is_safe_attr_name, is_safe_url,
    is_url_attr, needs_comment_key_encoding,
};

use std::fmt::{self, Display, Write as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PreEscaped<T>(pub T);

impl<T> PreEscaped<T> {
    #[inline]
    pub const fn new(inner: T) -> Self {
        Self(inner)
    }
}

impl<T: AsRef<str>> PreEscaped<T> {
    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

/// 共享 SSR 输出缓冲区：整棵组件树自顶向下写入同一块 `String`，零中间 `Html` 对象分配。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HtmlBuffer {
    inner: String,
}

impl HtmlBuffer {
    #[inline]
    pub fn new() -> Self {
        Self {
            inner: String::new(),
        }
    }

    #[inline]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            inner: String::with_capacity(cap),
        }
    }

    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        self.inner.reserve(additional);
    }

    #[inline]
    pub fn clear(&mut self) {
        self.inner.clear();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.inner
    }

    #[inline]
    pub fn into_string(self) -> String {
        self.inner
    }

    #[inline(always)]
    pub fn push_static(&mut self, s: &'static str) {
        self.inner.push_str(s);
    }

    #[inline(always)]
    pub fn push_raw(&mut self, s: &str) {
        self.inner.push_str(s);
    }

    #[inline]
    pub fn push_text(&mut self, s: &str) {
        self.push_escaped(s);
    }

    #[inline(always)]
    pub fn push_escaped(&mut self, s: &str) {
        escape_text_into(&mut self.inner, s);
    }

    #[inline(always)]
    pub fn push_attr_escaped(&mut self, s: &str) {
        escape_attr_into(&mut self.inner, s);
    }

    #[inline(always)]
    pub fn push_comment_key(&mut self, s: &str) {
        encode_comment_key_into(&mut self.inner, s);
    }

    #[inline(always)]
    pub fn push_i64_comment_key(&mut self, n: i64) {
        if n < 0 {
            self.inner.push_str("%2D");
            self.push_u64(n.unsigned_abs());
        } else {
            self.push_u64(n as u64);
        }
    }

    #[inline(always)]
    pub fn push_u64(&mut self, n: u64) {
        let mut buf = itoa::Buffer::new();
        self.inner.push_str(buf.format(n));
    }

    #[inline]
    pub fn push_i64(&mut self, n: i64) {
        let mut buf = itoa::Buffer::new();
        self.inner.push_str(buf.format(n));
    }

    #[inline]
    pub fn push_usize(&mut self, n: usize) {
        let mut buf = itoa::Buffer::new();
        self.inner.push_str(buf.format(n));
    }

    /// 将任意 `Display` 值流式转义写入文本节点，零中间 `String` 分配。
    #[inline]
    pub fn push_display_escaped(&mut self, value: &(impl Display + ?Sized)) {
        struct TextEscaper<'a>(&'a mut String);
        impl fmt::Write for TextEscaper<'_> {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                escape_text_into(self.0, s);
                Ok(())
            }
        }
        let _ = write!(TextEscaper(&mut self.inner), "{value}");
    }

    /// 将任意 `Display` 值流式转义写入属性值，零中间 `String` 分配。
    #[inline]
    pub fn push_display_attr_escaped(&mut self, value: &(impl Display + ?Sized)) {
        struct AttrEscaper<'a>(&'a mut String);
        impl fmt::Write for AttrEscaper<'_> {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                escape_attr_into(self.0, s);
                Ok(())
            }
        }
        let _ = write!(AttrEscaper(&mut self.inner), "{value}");
    }
}
