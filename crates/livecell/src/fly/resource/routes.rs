//! Resource 的四条地址。页面之间只用 URL 跳转，列表到编辑带的是 id 而不是进程内句柄，因此浏览器回退、粘贴链接与换进程重挂都能重建同一页。

use super::PageSkeletons;
use crate::sdui::MountCtx;
use percent_encoding::percent_decode_str;
use std::sync::Arc;

const CREATE_SEGMENT: &str = "create";
const EDIT_SEGMENT: &str = "edit";
/// host 在列表地址下挂的导出与导入路由，与 `create` 一样是静态段。
pub(crate) const EXPORT_SEGMENT: &str = "export";
pub(crate) const IMPORT_SEGMENT: &str = "import";

/// 详情、编辑与新建页地址上记着的列表地址，与登录、账户页回原页同一个参数名。
const RETURN_TO: &str = "return_to";
/// 与 `kxed_core::MAX_RETURN_PATH_BYTES` 同一上限，更长的地址不当作回列表的目标。
const MAX_RETURN_BYTES: usize = 2048;

/// 一个 Resource 的地址表。`base` 是列表页路径，其余三条由它派生。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceRoutes {
    base: String,
    id_param: String,
    skeletons: Arc<PageSkeletons>,
}

impl ResourceRoutes {
    /// `base` 允许写成 `users`、`/users` 或 `/users/`，一律归一成 `/users`。
    pub fn new(base: impl AsRef<str>) -> Self {
        Self {
            base: normalize(base.as_ref()),
            id_param: "id".to_string(),
            skeletons: Arc::default(),
        }
    }

    pub(crate) fn with_skeletons(mut self, skeletons: PageSkeletons) -> Self {
        self.skeletons = Arc::new(skeletons);
        self
    }

    /// 指向这几个页面的链接写的跳转占位。
    pub(crate) fn skeletons(&self) -> &PageSkeletons {
        &self.skeletons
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

    /// 表格状态在 URL 与 field store 里的命名空间。只保留字母、数字、`_` 与 `-`，其余字符换成 `-`，`/admin/users` 因此得到 `admin-users`。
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

    pub(crate) fn export(&self) -> String {
        format!("{}/{EXPORT_SEGMENT}", self.base)
    }

    pub(crate) fn import(&self) -> String {
        format!("{}/{IMPORT_SEGMENT}", self.base)
    }

    pub(crate) fn import_template(&self) -> String {
        format!("{}/{IMPORT_SEGMENT}/template", self.base)
    }

    pub(crate) fn import_errors(&self) -> String {
        format!("{}/{IMPORT_SEGMENT}/errors", self.base)
    }

    /// 与静态段 `create`、`export`、`import` 同名的 id 原样输出会命中那条路由；转义首字母后只匹配 `{id}`，runtime 按 percent 解码取回原值。
    pub fn view(&self, id: &str) -> String {
        let segment = match id {
            CREATE_SEGMENT | EXPORT_SEGMENT | IMPORT_SEGMENT => {
                format!("%{:02X}{}", id.as_bytes()[0], &id[1..])
            }
            _ => encode(id),
        };
        format!("{}/{segment}", self.base)
    }

    pub fn edit(&self, id: &str) -> String {
        format!("{}/{}/{EDIT_SEGMENT}", self.base, encode(id))
    }

    /// 给子页地址记上列表此刻的地址：筛选、排序与分页因此能在保存、删除、取消与出错后带回列表。
    /// `list` 就是 `index()` 或不是本列表的地址时 `url` 原样返回。
    pub fn append_return_to(&self, url: String, list: &str) -> String {
        if list == self.index() || returned_list(list, &self.index()).is_none() {
            return url;
        }
        let separator = if url.contains('?') { '&' } else { '?' };
        format!("{url}{separator}{RETURN_TO}={}", encode(list))
    }

    /// 本页 `return_to` 记着的列表地址；缺席或不是本 Resource 的列表时回到 `index()`。
    pub fn return_to(&self, query: Option<&str>) -> String {
        let index = self.index();
        query
            .and_then(|query| return_to_list(query, &index))
            .unwrap_or(index)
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

    /// 四条 pattern，按注册顺序给出。静态段的 `create` 排在参数段之前，阅读注册代码时顺序与 URL 特异性一致。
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
        self.bind_with(|name| ctx.param(name))
    }

    /// 路由参数来自页面 mount 或 host 的 HTTP 路由，两者都已 percent 解码。
    pub(crate) fn bind_with<'a>(&self, param: impl Fn(&str) -> Option<&'a str>) -> Option<Self> {
        let segments = self
            .base
            .split('/')
            .map(|segment| {
                if let Some(name) = segment
                    .strip_prefix('{')
                    .and_then(|name| name.strip_suffix('}'))
                {
                    param(name).map(encode)
                } else {
                    Some(segment.to_string())
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            base: normalize(&segments.join("/")),
            ..self.clone()
        })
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

/// 查询串里的 `return_to` 是 `list` 本身或它加查询串时取回这个地址，其余一律不认，回跳因此到不了别的页面。
pub(crate) fn return_to_list(query: &str, list: &str) -> Option<String> {
    let raw = query
        .trim_start_matches('?')
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(key, _)| *key == RETURN_TO)
        .map(|(_, value)| value)
        .next_back()?;
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    returned_list(&decoded, list).map(str::to_string)
}

fn returned_list<'a>(candidate: &'a str, list: &str) -> Option<&'a str> {
    let rest = candidate.strip_prefix(list)?;
    let accepted = candidate.len() <= MAX_RETURN_BYTES
        && (rest.is_empty() || rest.starts_with('?'))
        && !candidate.contains('#')
        && !candidate
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ');
    accepted.then_some(candidate)
}

fn encode(id: &str) -> String {
    kxed_utils::codec::encode_url_component(id)
}
