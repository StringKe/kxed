//! 命名路由反查：按名字取路径模板，填入参数并按路径段 percent-encode。

use super::AppCtx;
use crate::command::RouteNames;
use crate::handler::AppErr;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::fmt::Display;

/// RFC 3986 的 unreserved 字符原样保留，`?`、`#`、`%` 等全部编码；`/` 与 dot 段在编码前已被拒绝。
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

impl AppCtx {
    /// `MethodRoute::name` 登记的路由的相对路径：`ctx.route_url("orders.show", &[("id", "42")])?` 得到 `/orders/42`，
    /// 绝对地址另拼 `app.url`。参数值按路径段编码，`{*rest}` 通配段保留值里的 `/`；名字不存在、缺参数、参数为空、
    /// 普通参数含 `/` 或为 `.`、`..`、通配值有空段或 dot 段、给了路径里没有的参数时返回 500 `http_route_not_found`。
    /// ```
    /// use kxed_core::{AppCtx, AppErr};
    ///
    /// fn order_link(ctx: &AppCtx, id: u64) -> Result<String, AppErr> {
    ///     ctx.route_url("orders.show", &[("id", &id.to_string())])
    /// }
    /// ```
    pub fn route_url(&self, name: &str, params: &[(&str, &str)]) -> Result<String, AppErr> {
        let names = self.state::<RouteNames>();
        let Some(template) = names.as_deref().and_then(|names| names.path(name)) else {
            return Err(not_found(format_args!(
                "route name {name:?} is not registered; name the route with MethodRoute::name, for example get(show).name({name:?})"
            )));
        };
        fill(template, params)
            .map_err(|reason| not_found(format_args!("route {name:?} ({template}): {reason}")))
    }
}

fn not_found(detail: impl Display) -> AppErr {
    AppErr::wiring(detail).with_code("http_route_not_found")
}

fn fill(template: &str, params: &[(&str, &str)]) -> Result<String, String> {
    let mut used = vec![false; params.len()];
    let mut url = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        url.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after
            .find('}')
            .ok_or_else(|| "unclosed parameter".to_owned())?;
        let (wildcard, key) = match after[..close].strip_prefix('*') {
            Some(key) => (true, key),
            None => (false, &after[..close]),
        };
        let index = params
            .iter()
            .position(|(name, _)| *name == key)
            .ok_or_else(|| format!("missing parameter {key:?}"))?;
        used[index] = true;
        let value = params[index].1;
        if value.is_empty() {
            return Err(format!("parameter {key:?} is empty"));
        }
        if wildcard {
            // 空段与 dot 段会让路径变成 `//host` 或回到上一级，生成的地址用作 Location 时可被引向站外。
            let segments = value.split('/');
            if segments.clone().any(|part| matches!(part, "" | "." | "..")) {
                return Err(format!(
                    "wildcard parameter {key:?} has an empty, . or .. segment"
                ));
            }
            let encoded: Vec<String> = segments.map(segment).collect();
            url.push_str(&encoded.join("/"));
        } else {
            // 解码后多出 `/` 或成为 dot 段的路径被 `canonical_path` 判为无唯一解释，装了 Auth 或 Authz 时回 400。
            if value.contains('/') || matches!(value, "." | "..") {
                return Err(format!(
                    "parameter {key:?} contains / or is . or ..; a value spanning segments needs a {{*{key}}} wildcard"
                ));
            }
            url.push_str(&segment(value));
        }
        rest = &after[close + 1..];
    }
    url.push_str(rest);
    match used.iter().position(|used| !used) {
        Some(index) => Err(format!(
            "parameter {:?} is not in the path",
            params[index].0
        )),
        None => Ok(url),
    }
}

fn segment(value: &str) -> String {
    utf8_percent_encode(value, SEGMENT).to_string()
}
