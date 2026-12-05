//! 父记录由本次路由解析，关联 service 在每次挂载时重建，避免依赖某个进程的页面状态。

mod page;

pub use crate::fly::resource::{
    parse_relation_query, with_relation_query, EmbeddedRelation, ACTION_SELECT_RELATION,
    RELATION_QUERY_KEY,
};
use crate::fly::{ResourceContract, ResourceRoutes};
use crate::sdui::{LivecellRuntime, MountError};
use page::{BoundPage, PageKind};
use std::{str::FromStr, sync::Arc};

type Factory<O, R> = Arc<dyn Fn(O) -> R + Send + Sync>;

pub struct RelationPages<O, R> {
    routes: ResourceRoutes,
    owner_param: String,
    factory: Factory<O, R>,
}

impl<O, R> RelationPages<O, R>
where
    O: FromStr + Send + 'static,
    R: ResourceContract,
{
    /// factory 只构造绑定父记录的 service；权限和数据范围仍在每次操作时重新检查。
    pub fn new(
        routes: ResourceRoutes,
        owner_param: impl Into<String>,
        factory: impl Fn(O) -> R + Send + Sync + 'static,
    ) -> Self {
        Self {
            routes,
            owner_param: owner_param.into(),
            factory: Arc::new(factory),
        }
    }

    /// 注册失败必须中止宿主启动，不能向请求开放只注册了部分页面的 runtime。
    pub fn register(&self, runtime: &LivecellRuntime) -> Result<(), MountError> {
        for (path, page) in self.pages()? {
            runtime.page(path, move || page())?;
        }
        Ok(())
    }

    /// 四个页面的路由 pattern 与构造函数；父参数不在 base 里或与子记录参数同名时拒绝。
    pub(crate) fn pages(&self) -> Result<Vec<PatternPage<O, R>>, MountError> {
        let owner_segment = format!("{{{}}}", self.owner_param);
        if self.owner_param.is_empty()
            || self.owner_param == self.routes.id_param()
            || !self
                .routes
                .base()
                .split('/')
                .any(|segment| segment == owner_segment)
        {
            return Err(MountError::InvalidPath);
        }
        let kinds = [
            PageKind::List,
            PageKind::Create,
            PageKind::View,
            PageKind::Edit,
        ];
        Ok(self
            .routes
            .patterns()
            .into_iter()
            .zip(kinds)
            .map(|(path, kind)| {
                let (routes, owner_param) = (self.routes.clone(), self.owner_param.clone());
                let factory = self.factory.clone();
                let page: PageFactory<O, R> = Arc::new(move || {
                    BoundPage::new(routes.clone(), owner_param.clone(), factory.clone(), kind)
                });
                (path, page)
            })
            .collect())
    }

    pub(crate) fn routes(&self) -> &ResourceRoutes {
        &self.routes
    }

    /// Panel 内的关联页地址写成相对 Panel base 的路径，与 `Panel::resource` 一致。
    pub(crate) fn within(mut self, base: &str) -> Self {
        let joined = format!(
            "{}/{}",
            base.trim_end_matches('/'),
            self.routes.base().trim_start_matches('/')
        );
        self.routes = ResourceRoutes::new(joined).with_id_param(self.routes.id_param());
        self
    }
}

pub(crate) type PageFactory<O, R> = Arc<dyn Fn() -> BoundPage<O, R> + Send + Sync>;
/// 一个关联页：路由 pattern 与它的构造函数。
pub(crate) type PatternPage<O, R> = (String, PageFactory<O, R>);
