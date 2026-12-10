use super::Router;
use kxed_core::auth::{ActionSet, RouteAuthDecl};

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

    /// 为刚注册的 HTTP 路由设置 [`RouteAuthDecl`]（支持单路由及 `embedded_assets` 等一次注册多条路由的辅助方法）。
    pub fn with_auth_decl(&mut self, decl: RouteAuthDecl) -> &mut Self {
        let count = self.last_auth_decl_count.min(self.auth_decls.len());
        if count > 0 {
            let start = self.auth_decls.len() - count;
            for (_, _, slot) in &mut self.auth_decls[start..] {
                *slot = Some(decl.clone());
            }
        } else {
            self.startup_errors.push(
                "Router::action/public/with_auth_decl called before registering any HTTP route"
                    .to_owned(),
            );
        }
        self
    }

    /// 启用启动期严格路由授权声明校验：任何未绑定 `Action(...)` 或 `Public { reason }` 的 HTTP 端点将阻止启动。
    pub fn require_route_auth_decls(&mut self) -> &mut Self {
        self.strict_auth_decls = true;
        self
    }

    /// 返回全部 HTTP 路由的授权声明清单，供权限矩阵导出与启动期校验使用。
    pub fn route_auth_decls(&self) -> &[(String, Vec<String>, Option<RouteAuthDecl>)] {
        &self.auth_decls
    }

    /// 严格校验当前路由表中的每一条 HTTP 路由均具备合法的 [`RouteAuthDecl`]。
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
}
