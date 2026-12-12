//! 零 `unsafe` 共享输出缓冲区、两段式快慢路径 HTML 转义与动态属性安全校验。

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use smallvec::SmallVec;
use std::borrow::Cow;
use std::fmt::{self, Display, Write as _};
use std::ops::Deref;

/// 两段式快慢路径文本转义（转义 `&` `<` `>`）：
/// 先以无分支 `bytes().any`（LLVM 自动向量化）检测纯净文本直接整段拷贝；
/// 仅命中特殊字符时进入 `#[cold]` 切片块拷贝直写目标缓冲区，零中间堆分配。
#[inline]
pub fn escape_text_into(out: &mut String, input: &str) {
    if input.is_empty() {
        return;
    }
    if !input.bytes().any(|b| matches!(b, b'&' | b'<' | b'>')) {
        out.push_str(input);
        return;
    }
    escape_text_slow(out, input);
}

#[cold]
#[inline(never)]
fn escape_text_slow(out: &mut String, input: &str) {
    let bytes = input.as_bytes();
    out.reserve(bytes.len() + 8);
    let mut last = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => continue,
        };
        if last < i {
            out.push_str(&input[last..i]);
        }
        out.push_str(esc);
        last = i + 1;
    }
    if last < bytes.len() {
        out.push_str(&input[last..]);
    }
}

/// 两段式快慢路径属性转义（统一转义 `&` `<` `>` `"` `'`）。
#[inline]
pub fn escape_attr_into(out: &mut String, input: &str) {
    if input.is_empty() {
        return;
    }
    if !input
        .bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        out.push_str(input);
        return;
    }
    escape_attr_slow(out, input);
}

#[cold]
#[inline(never)]
fn escape_attr_slow(out: &mut String, input: &str) {
    let bytes = input.as_bytes();
    out.reserve(bytes.len() + 8);
    let mut last = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        if last < i {
            out.push_str(&input[last..i]);
        }
        out.push_str(esc);
        last = i + 1;
    }
    if last < bytes.len() {
        out.push_str(&input[last..]);
    }
}

/// 校验动态属性名是否安全：
/// - 非空且仅含 ASCII 字母、数字、`-`、`_`、`:`、`.`、`@`（支持 Alpine `@click` / `:class` / `x-on:*`）；
/// - 严禁 HTML 内联 `on*` 事件属性（如 `onclick`/`onerror`），防止动态属性展开注入脚本。
pub fn is_safe_attr_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    let bytes = name.as_bytes();
    let first = bytes[0];
    let valid_first = first.is_ascii_alphabetic() || matches!(first, b':' | b'@' | b'_');
    if !valid_first {
        return false;
    }
    if !bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.' | b'@'))
    {
        return false;
    }
    // 禁止原生内联事件属性 on*（但允许命名空间 `on:*` 经框架协议处理，此处动态 HTML 属性同样拦截纯 `on<alpha>`）
    if bytes.len() >= 3
        && bytes[0].eq_ignore_ascii_case(&b'o')
        && bytes[1].eq_ignore_ascii_case(&b'n')
        && bytes[2].is_ascii_alphabetic()
    {
        return false;
    }
    true
}

/// 校验 URL 属性值（`href`、`src`、`action`、`formaction` 等）是否安全，拦截 `javascript:` / `vbscript:` / 危险 `data:`。
#[inline]
pub fn is_safe_url(url: &str) -> bool {
    if !url.bytes().any(|b| b.is_ascii_control()) {
        return is_safe_url_clean(url.trim());
    }
    is_safe_url_slow(url)
}

#[cold]
#[inline(never)]
fn is_safe_url_slow(url: &str) -> bool {
    let cleaned: String = url.chars().filter(|c| !c.is_ascii_control()).collect();
    is_safe_url_clean(cleaned.trim())
}

#[inline]
fn is_safe_url_clean(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    // 相对路径、锚点、查询参数
    if trimmed.starts_with('/')
        || trimmed.starts_with('#')
        || trimmed.starts_with('?')
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
    {
        return !trimmed.starts_with("//") || is_safe_scheme_prefix(trimmed);
    }
    // 检查是否存在 scheme（首个 `:` 出现在 `/` `?` `#` 之前）
    let colon_pos = trimmed.find(':');
    let delim_pos = trimmed.find(['/', '?', '#']);
    match (colon_pos, delim_pos) {
        (Some(c), Some(d)) if c < d => is_allowed_scheme(&trimmed[..c]),
        (Some(c), None) => is_allowed_scheme(&trimmed[..c]),
        _ => true,
    }
}

fn is_safe_scheme_prefix(_url: &str) -> bool {
    // 允许协议相对 URL（如 //cdn.example.com/a.js），不构成 javascript: 注入
    true
}

fn is_allowed_scheme(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("http")
        || scheme.eq_ignore_ascii_case("https")
        || scheme.eq_ignore_ascii_case("mailto")
        || scheme.eq_ignore_ascii_case("tel")
}

/// 判断属性名是否为 URL 敏感属性。
#[inline]
pub fn is_url_attr(name: &str) -> bool {
    name.eq_ignore_ascii_case("href")
        || name.eq_ignore_ascii_case("src")
        || name.eq_ignore_ascii_case("action")
        || name.eq_ignore_ascii_case("formaction")
        || name.eq_ignore_ascii_case("xlink:href")
}

/// 包装已转义或受信任的原始 HTML 片段，写入 `HtmlBuffer` 时不再二次转义。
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

    #[inline]
    pub fn push_escaped(&mut self, s: &str) {
        escape_text_into(&mut self.inner, s);
    }

    #[inline]
    pub fn push_attr_escaped(&mut self, s: &str) {
        escape_attr_into(&mut self.inner, s);
    }

    #[inline]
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

/// 静态/动态属性字符串：静态切片走 `Cow::Borrowed`（0 堆分配），动态值走 `Cow::Owned`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AttrStr(Cow<'static, str>);

impl AttrStr {
    #[inline]
    pub const fn from_static(s: &'static str) -> Self {
        Self(Cow::Borrowed(s))
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }

    #[inline]
    pub fn into_cow(self) -> Cow<'static, str> {
        self.0
    }
}

impl Deref for AttrStr {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.0.as_ref()
    }
}

impl AsRef<str> for AttrStr {
    #[inline]
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl Display for AttrStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.as_ref())
    }
}

impl From<&'static str> for AttrStr {
    #[inline]
    fn from(s: &'static str) -> Self {
        Self(Cow::Borrowed(s))
    }
}

impl From<String> for AttrStr {
    #[inline]
    fn from(s: String) -> Self {
        Self(Cow::Owned(s))
    }
}

impl From<Cow<'static, str>> for AttrStr {
    #[inline]
    fn from(s: Cow<'static, str>) -> Self {
        Self(s)
    }
}

impl From<AttrStr> for String {
    #[inline]
    fn from(s: AttrStr) -> Self {
        s.0.into_owned()
    }
}

impl From<AttrStr> for Cow<'static, str> {
    #[inline]
    fn from(s: AttrStr) -> Self {
        s.0
    }
}

impl PartialEq<str> for AttrStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<AttrStr> for str {
    #[inline]
    fn eq(&self, other: &AttrStr) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<&str> for AttrStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<AttrStr> for &str {
    #[inline]
    fn eq(&self, other: &AttrStr) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<String> for AttrStr {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<AttrStr> for String {
    #[inline]
    fn eq(&self, other: &AttrStr) -> bool {
        self.as_str() == other.as_str()
    }
}

/// 动态属性展开包（支持 `..attrs` 语法与第三方插件动态注入属性），内部使用 `SmallVec` + `Cow<'static, str>` 零堆分配存储，写出时强制执行安全校验与转义。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttrBag {
    entries: SmallVec<[(AttrStr, Option<AttrStr>); 4]>,
}

impl Serialize for AttrBag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireAttrBag<'a> {
            entries: &'a [(AttrStr, Option<AttrStr>)],
        }
        WireAttrBag {
            entries: self.entries.as_slice(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AttrBag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct WireAttrBag {
            entries: Vec<(AttrStr, Option<AttrStr>)>,
        }
        let wire = WireAttrBag::deserialize(deserializer)?;
        Ok(Self {
            entries: SmallVec::from_vec(wire.entries),
        })
    }
}

impl AttrBag {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// 添加键值属性（若 `name` 不安全或在 URL 属性中传入不安全 URL，将被静默丢弃以保证纵深防御）。
    #[inline]
    pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.push_attr(name, value);
        self
    }

    /// 零堆分配添加静态键值属性。
    #[inline]
    pub fn attr_static(mut self, name: &'static str, value: &'static str) -> Self {
        self.push_attr_cow(Cow::Borrowed(name), Cow::Borrowed(value));
        self
    }

    /// 使用 `Cow<'static, str>` 添加键值属性（静态分支零堆分配）。
    #[inline]
    pub fn attr_cow(
        mut self,
        name: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
    ) -> Self {
        self.push_attr_cow(name, value);
        self
    }

    /// 添加布尔属性（无值，如 `disabled`、`hidden`）。
    #[inline]
    pub fn bool_attr(mut self, name: impl Into<String>, enabled: bool) -> Self {
        if enabled {
            let name = name.into();
            if is_safe_attr_name(&name) {
                self.upsert(AttrStr::from(name), None);
            }
        }
        self
    }

    /// 零堆分配添加静态布尔属性。
    #[inline]
    pub fn bool_attr_static(mut self, name: &'static str, enabled: bool) -> Self {
        self.push_bool_attr_cow(Cow::Borrowed(name), enabled);
        self
    }

    #[inline]
    pub fn push_attr(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        let value = value.into();
        if !is_safe_attr_name(&name) {
            return;
        }
        if is_url_attr(&name) && !is_safe_url(&value) {
            return;
        }
        self.upsert(AttrStr::from(name), Some(AttrStr::from(value)));
    }

    #[inline]
    pub fn push_attr_cow(
        &mut self,
        name: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
    ) {
        let name = name.into();
        let value = value.into();
        if !is_safe_attr_name(&name) {
            return;
        }
        if is_url_attr(&name) && !is_safe_url(&value) {
            return;
        }
        self.upsert(AttrStr::from(name), Some(AttrStr::from(value)));
    }

    #[inline]
    pub fn push_bool_attr_cow(&mut self, name: impl Into<Cow<'static, str>>, enabled: bool) {
        if enabled {
            let name = name.into();
            if is_safe_attr_name(&name) {
                self.upsert(AttrStr::from(name), None);
            }
        }
    }

    #[inline]
    fn upsert(&mut self, name: AttrStr, value: Option<AttrStr>) {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|(k, _)| k.as_str() == name.as_str())
        {
            existing.1 = value;
        } else {
            self.entries.push((name, value));
        }
    }

    #[inline]
    pub fn entries(&self) -> &[(AttrStr, Option<AttrStr>)] {
        self.entries.as_slice()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn write_to(&self, buf: &mut HtmlBuffer) {
        if self.entries.is_empty() {
            return;
        }
        let est: usize = self
            .entries
            .iter()
            .map(|(k, v)| k.len() + v.as_ref().map_or(1, |s| s.len() + 4))
            .sum();
        buf.reserve(est);
        for (k, v) in &self.entries {
            let k_str = k.as_str();
            if !is_safe_attr_name(k_str) {
                continue;
            }
            match v {
                Some(val) => {
                    let v_str = val.as_str();
                    if is_url_attr(k_str) && !is_safe_url(v_str) {
                        continue;
                    }
                    buf.push_static(" ");
                    buf.push_raw(k_str);
                    buf.push_static("=\"");
                    buf.push_attr_escaped(v_str);
                    buf.push_static("\"");
                }
                None => {
                    buf.push_static(" ");
                    buf.push_raw(k_str);
                }
            }
        }
    }
}
