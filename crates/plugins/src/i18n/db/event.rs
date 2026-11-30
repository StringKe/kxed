use super::DynamicTranslations;
use kxed_core::AppCtx;

/// 某条数据库动态翻译变更后在集群内广播的刷新信号。
#[kxed_runtime::event::event(name = "kxed.i18n.translation_updated")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationUpdated {
    pub locale: String,
    pub message_key: String,
}

#[kxed_runtime::event::on(TranslationUpdated, every_process)]
async fn reload_translations_on_update(ctx: &AppCtx, event: TranslationUpdated) {
    let Some(store) = ctx.state::<DynamicTranslations>() else {
        return;
    };
    if let Err(error) = store.reload().await {
        tracing::warn!(
            target: "kxed::i18n",
            locale = %event.locale,
            key = %event.message_key,
            error = %error,
            "failed to reload dynamic translations after broadcast"
        );
    }
}
