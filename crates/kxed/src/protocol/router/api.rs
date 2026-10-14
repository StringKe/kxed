//! `Router::api`：一条 `routes!(..)` 登记同时挂路由、进 OpenAPI 文档，路由表与文档只维护一份。

use super::Router;
use crate::protocol::methods::MethodRoute;
use kxed_plugin_openapi::{methods, Routes};

impl<Scope> Router<Scope> {
    /// 路径与方法取自 handler 上的 `#[utoipa::path]`，在 [`Router::group`] 里接在组前缀之后，文档路径与路由表一致。
    /// 冲突、保留路径与写错的路径按 [`Router::route`] 的同一规则成为启动错误，这一条不进文档。
    pub fn api(&mut self, (schemas, paths, route): Routes) -> &mut Self {
        for (path, item) in paths.paths {
            let path = if path.is_empty() && self.prefix.is_empty() {
                "/".to_owned()
            } else {
                path
            };
            let registered = self.table.len();
            self.route(
                &path,
                MethodRoute::documented(route.clone(), methods(&item)),
            );
            if let Some(info) = self.table.get(registered) {
                let full = info.path.clone();
                self.api_docs.add(&full, item, schemas.clone());
            }
        }
        self
    }
}
