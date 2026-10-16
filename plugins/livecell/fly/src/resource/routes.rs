//! Resource 的四条地址。页面之间只用 URL 跳转，列表到编辑带的是 id 而不是进程内句柄，
//! 因此浏览器回退、粘贴链接与换进程重挂都能重建同一页。

use kxed_livecell_sdui::MountCtx;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// 路径分量里只保留 URL 无需转义的四个符号。`/` 与 `%` 因此不会把一个 id 拆成两段，
/// runtime 的路由匹配按 percent 解码取回原值。
const PATH_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

const CREATE_SEGMENT: &str = "create";
const EDIT_SEGMENT: &str = "edit";

/// 一个 Resource 的地址表。`base` 是列表页路径，其余三条由它派生。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceRoutes {
    base: String,
    id_param: String,
}

impl ResourceRoutes {
    /// `base` 允许写成 `users`、`/users` 或 `/users/`，一律归一成 `/users`。
    pub fn new(base: impl AsRef<str>) -> Self {
        Self {
            base: normalize(base.as_ref()),
            id_param: "id".to_string(),
        }
    }

    /// 路由 pattern 里的参数名。宿主注册 `/users/{id}` 时用的名字必须与这里一致。
    pub fn with_id_param(mut self, name: impl Into<String>) -> Self {
        self.id_param = name.into();
        self
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn id_param(&self) -> &str {
        &self.id_param
    }

    /// 表格状态在 URL 与 field store 里的命名空间。只保留字母、数字、`_` 与 `-`，
    /// 其余字符换成 `-`，`/admin/users` 因此得到 `admin-users`。
    pub fn key(&self) -> String {
        let mapped: String = self
            .base
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
                    character
                } else {
                    '-'
                }
            })
            .collect();
        let key = mapped.trim_matches('-').to_string();
        if key.is_empty() {
            "records".to_string()
        } else {
            key
        }
    }

    pub fn index(&self) -> String {
        if self.base.is_empty() {
            "/".to_string()
        } else {
            self.base.clone()
        }
    }

    /// 列表页的上一级：Panel 下是面板首页，关联列表是父记录页。列表本身就在根路径时没有上一级。
    pub(crate) fn parent(&self) -> Option<String> {
        let (parent, _) = self.base.rsplit_once('/')?;
        Some(if parent.is_empty() { "/" } else { parent }.to_string())
    }

    pub fn create(&self) -> String {
        format!("{}/{CREATE_SEGMENT}", self.base)
    }

    /// 与静态段 `create` 同名的 id 原样输出会命中新建页；转义首字母后只匹配 `{id}`，
    /// runtime 按 percent 解码取回原值。
    pub fn view(&self, id: &str) -> String {
        let segment = match id {
            CREATE_SEGMENT => format!("%{:02X}{}", id.as_bytes()[0], &id[1..]),
            _ => encode(id),
        };
        format!("{}/{segment}", self.base)
    }

    pub fn edit(&self, id: &str) -> String {
        format!("{}/{}/{EDIT_SEGMENT}", self.base, encode(id))
    }

    pub fn index_pattern(&self) -> String {
        self.index()
    }

    pub fn create_pattern(&self) -> String {
        self.create()
    }

    pub fn view_pattern(&self) -> String {
        format!("{}/{{{}}}", self.base, self.id_param)
    }

    pub fn edit_pattern(&self) -> String {
        format!("{}/{{{}}}/{EDIT_SEGMENT}", self.base, self.id_param)
    }

    /// 四条 pattern，按注册顺序给出。静态段的 `create` 排在参数段之前，
    /// 阅读注册代码时顺序与 URL 特异性一致。
    pub fn patterns(&self) -> [String; 4] {
        [
            self.index_pattern(),
            self.create_pattern(),
            self.view_pattern(),
            self.edit_pattern(),
        ]
    }

    /// 从本次 mount 的路由参数里取 id 原文。runtime 已经做过 percent 解码。
    pub fn id_of<'a>(&self, ctx: &'a MountCtx<'_>) -> Option<&'a str> {
        ctx.param(&self.id_param).filter(|value| !value.is_empty())
    }

    pub(crate) fn bind(&self, ctx: &MountCtx<'_>) -> Option<Self> {
        let segments = self
            .base
            .split('/')
            .map(|segment| {
                if let Some(name) = segment
                    .strip_prefix('{')
                    .and_then(|name| name.strip_suffix('}'))
                {
                    ctx.param(name).map(encode)
                } else {
                    Some(segment.to_string())
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self::new(segments.join("/")).with_id_param(&self.id_param))
    }
}

/// 标题规整成路径段：ASCII 字母数字转小写，其余字符连成一个 `-`，`Order Lines` 得到 `order-lines`。
pub(crate) fn slug(label: &str) -> String {
    let mut slug = String::with_capacity(label.len());
    for character in label.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "records".to_string()
    } else {
        slug.to_string()
    }
}

fn normalize(base: &str) -> String {
    let trimmed = base.trim().trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}

fn encode(id: &str) -> String {
    utf8_percent_encode(id, PATH_ESCAPE).to_string()
}
