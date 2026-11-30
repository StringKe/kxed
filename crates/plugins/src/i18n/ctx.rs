#[cfg(feature = "i18n-db")]
use crate::i18n::DynamicTranslations;
use kxed_core::{AppCtx, AppErr};
use kxed_i18n::I18n;
use std::sync::Arc;

/// 后台任务与没有请求的上下文按默认语言或给定输入取文案。
pub trait AppCtxI18n {
    fn i18n(&self) -> Result<Arc<I18n>, AppErr>;

    #[cfg(feature = "i18n-db")]
    #[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
    fn dynamic_translations(&self) -> Result<Arc<DynamicTranslations>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxI18n for C {
    #[track_caller]
    fn i18n(&self) -> Result<Arc<I18n>, AppErr> {
        self.as_ref().require_state::<I18n>()
    }

    #[cfg(feature = "i18n-db")]
    #[track_caller]
    fn dynamic_translations(&self) -> Result<Arc<DynamicTranslations>, AppErr> {
        self.as_ref().require_state::<DynamicTranslations>()
    }
}
