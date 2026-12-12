use super::event_scope::ScopeHasher;
use crate::block::ListKey;
use crate::buffer::{encode_comment_key_into, needs_comment_key_encoding, HtmlBuffer};
use std::borrow::Cow;

/// SSR 事件路径栈上借用键（仅在实际输出事件属性时延迟转为拥有态 `ListKey`，无事件列表零堆分配）。
#[doc(hidden)]
pub enum SinkPathKey<'a> {
    UInt(u64),
    Int(i64),
    Str(&'a str),
    Owned(ListKey),
}

impl SinkPathKey<'_> {
    #[inline]
    pub(super) fn to_list_key(&self) -> ListKey {
        match self {
            Self::UInt(v) => ListKey::UInt(*v),
            Self::Int(v) => ListKey::Int(*v),
            Self::Str(s) => ListKey::Str((*s).to_owned()),
            Self::Owned(k) => k.clone(),
        }
    }
}

/// 零堆分配 `@for ... key=expr` 列表键写入器（整数走 `itoa` 栈缓冲与 `ListKey::UInt/Int`，0 次堆分配）。
pub trait RenderKey {
    fn write_key_to(&self, buf: &mut HtmlBuffer);
    fn to_list_key(&self) -> ListKey;

    #[doc(hidden)]
    #[inline]
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        f(SinkPathKey::Owned(self.to_list_key()))
    }

    #[inline]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        let mut buf = HtmlBuffer::new();
        self.write_key_to(&mut buf);
        f(buf.as_str())
    }

    #[inline]
    fn matches_list_key(&self, key: &ListKey) -> bool {
        self.to_list_key() == *key
    }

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
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        (**self).with_sink_key(f)
    }

    #[inline(always)]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        (**self).with_encoded_key(f)
    }

    #[inline(always)]
    fn matches_list_key(&self, key: &ListKey) -> bool {
        (**self).matches_list_key(key)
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
                fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
                    f(SinkPathKey::UInt(*self as u64))
                }

                #[inline(always)]
                fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
                    let mut buf = itoa::Buffer::new();
                    f(buf.format(*self as u64))
                }

                #[inline(always)]
                fn matches_list_key(&self, key: &ListKey) -> bool {
                    matches!(key, ListKey::UInt(v) if *v == *self as u64)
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
                    buf.push_i64_comment_key(*self as i64);
                }

                #[inline(always)]
                fn to_list_key(&self) -> ListKey {
                    ListKey::Int(*self as i64)
                }

                #[inline(always)]
                fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
                    f(SinkPathKey::Int(*self as i64))
                }

                #[inline(always)]
                fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
                    let v = *self as i64;
                    if v >= 0 {
                        let mut buf = itoa::Buffer::new();
                        f(buf.format(v as u64))
                    } else {
                        let mut ibuf = itoa::Buffer::new();
                        let digits = ibuf.format(v.unsigned_abs());
                        let mut out = String::with_capacity(3 + digits.len());
                        out.push_str("%2D");
                        out.push_str(digits);
                        f(&out)
                    }
                }

                #[inline(always)]
                fn matches_list_key(&self, key: &ListKey) -> bool {
                    matches!(key, ListKey::Int(v) if *v == *self as i64)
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

#[inline]
fn with_encoded_str_key<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    if !needs_comment_key_encoding(s) {
        f(s)
    } else {
        let mut encoded = String::with_capacity(s.len() + 8);
        encode_comment_key_into(&mut encoded, s);
        f(&encoded)
    }
}

impl RenderKey for str {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_comment_key(self);
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.to_owned())
    }

    #[inline(always)]
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        f(SinkPathKey::Str(self))
    }

    #[inline]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        with_encoded_str_key(self, f)
    }

    #[inline]
    fn matches_list_key(&self, key: &ListKey) -> bool {
        matches!(key, ListKey::Str(s) if s == self)
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_str_key(self);
    }
}

impl RenderKey for String {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_comment_key(self);
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.clone())
    }

    #[inline(always)]
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        f(SinkPathKey::Str(self.as_str()))
    }

    #[inline]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        with_encoded_str_key(self, f)
    }

    #[inline]
    fn matches_list_key(&self, key: &ListKey) -> bool {
        matches!(key, ListKey::Str(s) if s == self)
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_str_key(self);
    }
}

impl RenderKey for Cow<'_, str> {
    #[inline]
    fn write_key_to(&self, buf: &mut HtmlBuffer) {
        buf.push_comment_key(self.as_ref());
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.as_ref().to_owned())
    }

    #[inline(always)]
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        f(SinkPathKey::Str(self.as_ref()))
    }

    #[inline]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        with_encoded_str_key(self.as_ref(), f)
    }

    #[inline]
    fn matches_list_key(&self, key: &ListKey) -> bool {
        matches!(key, ListKey::Str(s) if s == self.as_ref())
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
        buf.push_comment_key(self.encode_utf8(&mut tmp));
    }

    #[inline]
    fn to_list_key(&self) -> ListKey {
        ListKey::Str(self.to_string())
    }

    #[inline]
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        let mut tmp = [0u8; 4];
        f(SinkPathKey::Str(self.encode_utf8(&mut tmp)))
    }

    #[inline]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        let mut tmp = [0u8; 4];
        with_encoded_str_key(self.encode_utf8(&mut tmp), f)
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
        ListKey::Str(if *self { "true" } else { "false" }.to_owned())
    }

    #[inline(always)]
    fn with_sink_key<R>(&self, f: impl FnOnce(SinkPathKey<'_>) -> R) -> R {
        f(SinkPathKey::Str(if *self { "true" } else { "false" }))
    }

    #[inline]
    fn with_encoded_key<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        f(if *self { "true" } else { "false" })
    }

    #[inline]
    fn matches_list_key(&self, key: &ListKey) -> bool {
        let expected = if *self { "true" } else { "false" };
        matches!(key, ListKey::Str(s) if s == expected)
    }

    #[inline]
    fn hash_into_scope(&self, hasher: &mut ScopeHasher) {
        hasher.write_str_key(if *self { "true" } else { "false" });
    }
}
