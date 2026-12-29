use super::Router;
use kxed_core::auth::{ActionSet, RouteAuthDecl};
use kxed_core::http::Router as CoreRouter;

/// 按 `CoreRouter::try_nest` 的规则给出子路由树挂载之后的完整路径。
pub(super) fn nested_paths(prefix: &str, router: &CoreRouter) -> Vec<String> {
    let prefix = prefix.trim_end_matches('/');
    router
        .paths()
        .map(|path| match path {
            "/" if !prefix.is_empty() => prefix.to_owned(),
            _ => format!("{prefix}{path}"),
        })
        .collect()
}

impl<S> Router<S> {
    /// 为刚注册的 HTTP 路由绑定强类型 [`ActionSet`] 授权声明。
    pub fn action<A: ActionSet>(&mut self, action: A) -> &mut Self {
        self.with_auth_decl(RouteAuthDecl::action(action))
    }

    /// 为刚注册的 HTTP 路由绑定动作 ID 授权声明。
    pub fn action_id(&mut self, action_id: impl Into<String>) -> &mut Self {
        self.with_auth_decl(RouteAuthDecl::Action(action_id.into()))
    }

    /// 显式将刚注册的 HTTP 路由标记为公开端点（必须提供非空理由）。
    pub fn public(&mut self, reason: impl Into<String>) -> &mut Self {
        self.with_auth_decl(RouteAuthDecl::Public {
            reason: reason.into(),
        })
    }

    /// 为紧前面那一次注册的 HTTP 路由设置 [`RouteAuthDecl`]；`resource`、`embedded_assets`、`nest_http`、`merge_http` 一次注册多条，全部共用它。
    /// 紧前面是组、域名组、WebSocket 或 `fallback` 时记为启动错误。
    pub fn with_auth_decl(&mut self, decl: RouteAuthDecl) -> &mut Self {
        let count = self.last_auth_decl_count.min(self.auth_decls.len());
        if count > 0 {
            let start = self.auth_decls.len() - count;
            for (_, _, slot) in &mut self.auth_decls[start..] {
                *slot = Some(decl.clone());
            }
        } else {
            self.startup_errors.push(
                "Router::action/public/with_auth_decl must directly follow an HTTP route registration; declare routes of a group or host inside its closure"
                    .to_owned(),
            );
        }
        self
    }

    /// 返回全部 HTTP 路由的授权声明清单，供权限矩阵导出与启动期校验使用。
    /// 组内路由给出完整路径，域名组的路径前带域名，例如 `host "a.example.com" /users`；从底层路由树挂进来的方法列成 `*`。
    pub fn route_auth_decls(&self) -> &[(String, Vec<String>, Option<RouteAuthDecl>)] {
        &self.auth_decls
    }

    /// 严格校验清单里的每一条 HTTP 路由（含组与域名组内的）均具备合法的 [`RouteAuthDecl`]，返回全部问题。
    pub fn validate_route_auth_decls(&self) -> std::result::Result<(), Vec<String>> {
        let mut errors = Vec::new();
        for (path, methods, decl) in &self.auth_decls {
            let label = format!("{} {path}", methods.join("|"));
            match decl {
                Some(RouteAuthDecl::Action(id)) if id.trim().is_empty() => {
                    errors.push(format!("HTTP route `{label}` has an empty Action id"));
                }
                Some(RouteAuthDecl::Public { reason }) if reason.trim().is_empty() => {
                    errors.push(format!(
                        "HTTP route `{label}` is declared Public with an empty reason"
                    ));
                }
                Some(_) => {}
                None => {
                    errors.push(format!(
                        "HTTP route `{label}` is missing RouteAuthDecl (call .action(...) or .public(reason))"
                    ));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// 底层路由树只给得出路径，方法列成 `*`；随后的声明标记这次挂进来的全部路径。
    pub(super) fn list_mounted(&mut self, paths: Vec<String>) {
        self.last_auth_decl_count = paths.len();
        self.auth_decls.extend(
            paths
                .into_iter()
                .map(|path| (path, vec!["*".to_owned()], None)),
        );
    }
}

impl Router {
    /// 要求整张路由表（含组与域名组内）的每条 HTTP 路由都绑定 `Action(...)` 或 `Public { reason }`，缺一条应用就启动失败，`config check` 报同一条错误。
    /// 只在顶层：开关管的是整个应用，写在组里是编译错误。
    /// ```compile_fail,E0599
    /// let mut router = kxed::http::Router::new();
    /// router.group("/admin", |admin| {
    ///     admin.require_route_auth_decls();
    /// });
    /// ```
    pub fn require_route_auth_decls(&mut self) -> &mut Self {
        self.strict_auth_decls = true;
        self
    }

    /// 严格模式下把全部问题合成一条错误；没开严格模式时恒为 `None`。
    pub(crate) fn auth_decl_error(&self) -> Option<String> {
        if !self.strict_auth_decls {
            return None;
        }
        self.validate_route_auth_decls()
            .err()
            .map(|errors| errors.join("; "))
    }
}
