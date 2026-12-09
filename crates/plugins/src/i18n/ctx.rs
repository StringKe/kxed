use crate::i18n::sites::SiteCatalogRegistry;
#[cfg(feature = "i18n-db")]
use crate::i18n::DynamicTranslations;
use crate::i18n::SiteI18n;
use kxed_core::{AppCtx, AppErr};
use kxed_i18n::I18n;
use kxed_web_site::AppCtxSite;
use std::sync::Arc;

/// 后台任务与请求上下文取文案：支持全局 [`I18n`] 以及按当前请求 `SitePolicy.locale.catalog` 分层解析的 [`SiteI18n`]。
pub trait AppCtxI18n {
    fn i18n(&self) -> Result<Arc<I18n>, AppErr>;

    /// 按当前请求 `SitePolicy.locale.catalog` 构造站点感知翻译视图；无站点词库时回退全局词库。
    fn site_i18n(&self) -> Result<SiteI18n, AppErr>;

    /// 按显式指定的站点词库域构造分层翻译视图；传入 `None` 或未注册域名时回退全局词库。
    fn i18n_for_site(&self, catalog: Option<&str>) -> Result<SiteI18n, AppErr>;

    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    fn dynamic_translations(&self) -> Result<Arc<DynamicTranslations>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxI18n for C {
    #[track_caller]
    fn i18n(&self) -> Result<Arc<I18n>, AppErr> {
        self.as_ref().require_state::<I18n>()
    }

    #[track_caller]
    fn site_i18n(&self) -> Result<SiteI18n, AppErr> {
        let policy = self.as_ref().site_policy();
        let catalog = policy
            .as_deref()
            .and_then(|policy| policy.locale.catalog.as_deref());
        self.i18n_for_site(catalog)
    }

    #[track_caller]
    fn i18n_for_site(&self, catalog: Option<&str>) -> Result<SiteI18n, AppErr> {
        let ctx = self.as_ref();
        let base = ctx.require_state::<I18n>()?;
        let site = catalog.and_then(|name| {
            ctx.state::<SiteCatalogRegistry>()
                .and_then(|registry| registry.get(name))
        });
        Ok(SiteI18n::new(base, site, catalog.map(str::to_owned)))
    }

    #[cfg(feature = "i18n-db")]
    #[track_caller]
    fn dynamic_translations(&self) -> Result<Arc<DynamicTranslations>, AppErr> {
        self.as_ref().require_state::<DynamicTranslations>()
    }
}
