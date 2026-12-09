#[cfg(feature = "i18n")]
use super::I18nRenderRuntime;
#[cfg(any(feature = "i18n", feature = "auth"))]
use super::RequestTemplateData;
#[cfg(feature = "auth")]
use super::TemplateUserView;
use super::{current_request_data, ContextExtender};
use kxed_core::{AppCtx, AppErr};
use serde::Serialize;
use serde_json::{Map, Value};
#[cfg(feature = "i18n")]
use std::sync::Arc;

/// 构造请求级 `kxed` 上下文并与调用方上下文合并；调用方显式传入的任何键始终优先。
pub(crate) fn merge_kxed_context<S: Serialize>(
    ctx: &AppCtx,
    extenders: &[ContextExtender],
    context: S,
) -> Result<Value, AppErr> {
    let mut value = serde_json::to_value(context)
        .map_err(|error| AppErr::wiring(format_args!("template context serialization: {error}")))?;
    let auto_kxed = build_kxed_map(ctx, extenders);
    match &mut value {
        Value::Null => {
            let mut root = Map::new();
            root.insert("kxed".to_owned(), Value::Object(auto_kxed));
            Ok(Value::Object(root))
        }
        Value::Object(root) => {
            match root.get_mut("kxed") {
                None => {
                    root.insert("kxed".to_owned(), Value::Object(auto_kxed));
                }
                Some(Value::Object(caller_kxed)) => {
                    for (key, val) in auto_kxed {
                        caller_kxed.entry(key).or_insert(val);
                    }
                }
                Some(_) => {}
            }
            Ok(value)
        }
        _ => Ok(value),
    }
}

fn build_kxed_map(ctx: &AppCtx, extenders: &[ContextExtender]) -> Map<String, Value> {
    let request = current_request_data();
    let mut map = Map::new();

    if let Some(path) = request.as_deref().and_then(|d| d.path.as_deref()) {
        map.insert("path".to_owned(), Value::String(path.to_owned()));
    }

    #[cfg(feature = "i18n")]
    insert_i18n_fields(ctx, request.as_deref(), &mut map);

    #[cfg(feature = "auth")]
    insert_user_field(ctx, request.as_deref(), &mut map);

    #[cfg(feature = "session")]
    if let Some(data) = request.as_deref() {
        if let Some(token) = &data.csrf_token {
            map.insert("csrf_token".to_owned(), Value::String(token.clone()));
        }
        if let Some(flash) = &data.flash {
            map.insert("flash".to_owned(), Value::Object(flash.clone()));
        }
        if let Some(old) = &data.old {
            map.insert("old".to_owned(), old.clone());
        }
    }

    for extender in extenders {
        extender(ctx, &mut map);
    }
    map
}

#[cfg(feature = "i18n")]
fn insert_i18n_fields(
    ctx: &AppCtx,
    request: Option<&RequestTemplateData>,
    map: &mut Map<String, Value>,
) {
    let locale = request
        .and_then(|data| data.locale.clone())
        .or_else(|| {
            ctx.state::<crate::i18n::LanguageSetup>()
                .map(|setup| setup.default_locale().clone())
        })
        .or_else(|| {
            ctx.state::<kxed_i18n::I18n>()
                .map(|i18n| i18n.default_locale().clone())
        });
    if let Some(locale) = locale {
        let dir = locale.direction();
        map.insert(
            "locale".to_owned(),
            Value::String(locale.as_str().to_owned()),
        );
        map.insert("dir".to_owned(), Value::String(dir.as_str().to_owned()));
        map.insert("is_rtl".to_owned(), Value::Bool(dir.is_rtl()));
    }
    let locales: Vec<Value> = request
        .filter(|data| !data.locales.is_empty())
        .map(|data| data.locales.iter().cloned().map(Value::String).collect())
        .or_else(|| {
            ctx.state::<crate::i18n::LanguageSetup>().map(|setup| {
                setup
                    .supported()
                    .iter()
                    .map(|loc| Value::String(loc.as_str().to_owned()))
                    .collect()
            })
        })
        .or_else(|| {
            ctx.state::<kxed_i18n::I18n>().map(|i18n| {
                i18n.supported()
                    .iter()
                    .map(|loc| Value::String(loc.as_str().to_owned()))
                    .collect()
            })
        })
        .unwrap_or_default();
    if !locales.is_empty() {
        map.insert("locales".to_owned(), Value::Array(locales));
    }
}

#[cfg(feature = "i18n")]
pub(super) fn resolve_i18n_runtime(
    ctx: &AppCtx,
    request: Option<&RequestTemplateData>,
) -> Option<I18nRenderRuntime> {
    if let Some(data) = request {
        if let (Some(locale), Some(catalog)) = (&data.locale, &data.catalog) {
            return Some(I18nRenderRuntime {
                locale: locale.clone(),
                fallback_locale: data
                    .fallback_locale
                    .clone()
                    .unwrap_or_else(|| catalog.fallback().clone()),
                catalog: Arc::clone(catalog),
                site_catalog: data.site_catalog.clone(),
            });
        }
    }
    if let Some(i18n) = ctx.state::<kxed_i18n::I18n>() {
        use kxed_web_site::AppCtxSite as _;
        let policy = ctx.site_policy();
        let site_catalog = policy
            .as_deref()
            .and_then(|policy| policy.locale.catalog.as_deref())
            .and_then(|name| {
                ctx.state::<crate::i18n::sites::SiteCatalogRegistry>()
                    .and_then(|registry| registry.get(name))
            });
        return Some(I18nRenderRuntime {
            locale: i18n.default_locale().clone(),
            fallback_locale: i18n.default_locale().clone(),
            catalog: i18n.shared_catalog(),
            site_catalog,
        });
    }
    None
}

#[cfg(feature = "auth")]
fn insert_user_field(
    ctx: &AppCtx,
    request: Option<&RequestTemplateData>,
    map: &mut Map<String, Value>,
) {
    let user = request.and_then(|data| data.user.clone()).or_else(|| {
        ctx.identity().map(|identity| TemplateUserView {
            id: identity.subject().to_owned(),
            actor_type: identity.guard().as_str().to_owned(),
            roles: Vec::new(),
        })
    });
    if let Some(user) = user {
        if let Ok(serialized) = serde_json::to_value(user) {
            map.insert("user".to_owned(), serialized);
        }
    }
}
