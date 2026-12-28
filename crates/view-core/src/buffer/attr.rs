use super::{HtmlBuffer, is_safe_attr_name, is_safe_url, is_url_attr};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use smallvec::SmallVec;
use std::borrow::Cow;
use std::fmt::{self, Display};
use std::ops::Deref;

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

/// 动态属性展开包（支持 `..attrs` 语法与第三方插件动态注入属性），内部用 `SmallVec`（内联 4 项）与
/// `Cow<'static, str>` 存储，写出时强制执行安全校验与转义。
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
