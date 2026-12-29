//! 资源路由：一次登记一种资源的 CRUD 路由，路径与路由名按固定约定生成。

use super::Router;
use crate::protocol::methods::{self, MethodRoute};
use kxed_core::http::handler::Handler;

/// [`Router::resource`] 的动作表，只登记给出的动作；路径参数名是 `id`，handler 用 `Path<T>` 取。
/// ```
/// use kxed::http::ResourceRoutes;
///
/// async fn index() -> &'static str {
///     "posts"
/// }
///
/// async fn show(kxed::http::extract::Path(id): kxed::http::extract::Path<u64>) -> String {
///     format!("post {id}")
/// }
///
/// let mut router = kxed::http::Router::new();
/// router.resource("posts", ResourceRoutes::new().index(index).show(show));
/// ```
#[derive(Default)]
#[must_use]
pub struct ResourceRoutes {
    index: Option<MethodRoute>,
    create: Option<MethodRoute>,
    store: Option<MethodRoute>,
    show: Option<MethodRoute>,
    edit: Option<MethodRoute>,
    update: Option<MethodRoute>,
    destroy: Option<MethodRoute>,
}

macro_rules! actions {
    ($($action:ident => $method:ident, $doc:literal;)*) => {
        impl ResourceRoutes {
            $(
                #[doc = $doc]
                pub fn $action<H, T>(mut self, handler: H) -> Self
                where
                    H: Handler<T, ()>,
                    T: 'static,
                {
                    self.$action = Some(methods::$method(handler));
                    self
                }
            )*
        }
    };
}

actions! {
    index => get, "列表：GET `/<name>`，路由名 `<name>.index`。";
    create => get, "新建表单：GET `/<name>/create`，路由名 `<name>.create`。";
    store => post, "保存新建：POST `/<name>`，路由名 `<name>.store`。";
    show => get, "详情：GET `/<name>/{id}`，路由名 `<name>.show`。";
    edit => get, "编辑表单：GET `/<name>/{id}/edit`，路由名 `<name>.edit`。";
    destroy => delete, "删除：DELETE `/<name>/{id}`，路由名 `<name>.destroy`。";
}

impl ResourceRoutes {
    pub fn new() -> Self {
        Self::default()
    }

    /// 保存修改：PUT 与 PATCH `/<name>/{id}` 共用这个 handler，路由名 `<name>.update`。
    pub fn update<H, T>(mut self, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.update = Some(methods::put(handler.clone()).patch(handler));
        self
    }
}

impl<Scope> Router<Scope> {
    /// 按 `routes` 给出的动作登记 `/<name>` 下的 CRUD 路由，路由名是 `<name>.<动作>`，`./app routes` 逐条列出；在 [`Router::group`] 里路径接在组前缀之后，名字不带前缀。
    /// `name` 是一个路径段，只含字母、数字、`_` 与 `-`，否则是启动错误；不做嵌套资源与 shallow 路由，父资源下的路由用组写。
    /// 随后的 `.action(..)`、`.public(..)` 标记这次登记的全部动作；各动作要不同声明时逐条用 [`Router::route`] 登记。
    pub fn resource(&mut self, name: &str, routes: ResourceRoutes) -> &mut Self {
        let segment = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        if !segment {
            self.startup_errors.push(format!(
                "resource name {name:?} must be one path segment of letters, digits, '_' or '-', for example \"posts\""
            ));
            return self;
        }
        let ResourceRoutes {
            index,
            create,
            store,
            show,
            edit,
            update,
            destroy,
        } = routes;
        let base = format!("/{name}");
        let member = format!("{base}/{{id}}");
        let before = self.auth_decls.len();
        for (path, action, route) in [
            (base.clone(), "index", index),
            (format!("{base}/create"), "create", create),
            (base, "store", store),
            (member.clone(), "show", show),
            (format!("{member}/edit"), "edit", edit),
            (member.clone(), "update", update),
            (member, "destroy", destroy),
        ] {
            if let Some(route) = route {
                self.route(&path, route.name(format!("{name}.{action}")));
            }
        }
        self.last_auth_decl_count = self.auth_decls.len() - before;
        self
    }
}
