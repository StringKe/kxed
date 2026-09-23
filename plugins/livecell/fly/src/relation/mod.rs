//! 父记录由本次路由解析，关联 service 在每次挂载时重建，避免依赖某个进程的页面状态。

mod page;

use crate::{ResourceContract, ResourceRoutes};
use kxed_livecell_sdui::{LivecellRuntime, MountError};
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
        for (path, kind) in self.routes.patterns().into_iter().zip([
            PageKind::List,
            PageKind::Create,
            PageKind::View,
            PageKind::Edit,
        ]) {
            let routes = self.routes.clone();
            let owner_param = self.owner_param.clone();
            let factory = self.factory.clone();
            runtime.page(path, move || {
                BoundPage::new(routes.clone(), owner_param.clone(), factory.clone(), kind)
            })?;
        }
        Ok(())
    }
}
