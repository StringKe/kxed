use crate::templates::request_ctx::with_current_render;
use minijinja::value::ValueKind;
use minijinja::{Environment, ErrorKind, State, Value};

/// 在模板环境预装内建函数：`csrf_field`、`route`、`asset_url` 及按 feature 启用的多语言、认证授权与特性开关桥接函数。
pub(crate) fn install(env: &mut Environment<'static>) {
    env.add_function("csrf_field", csrf_field_fn);
    env.add_function("route", route_fn);
    env.add_function("asset_url", asset_url_fn);
    #[cfg(feature = "i18n")]
    env.add_function("t", translate_fn);
    #[cfg(feature = "auth")]
    {
        env.add_function("is_authenticated", is_authenticated_fn);
        env.add_function("has_role", has_role_fn);
    }
    #[cfg(feature = "authz")]
    {
        env.add_function("has_permission", has_permission_fn);
        env.add_function("can", has_permission_fn);
    }
    #[cfg(feature = "features")]
    env.add_function("feature_enabled", feature_enabled_fn);
}

/// 基于上下文中 `kxed.csrf_token` 输出已转义的隐藏表单字段；无 token 时返回空字符串。
fn csrf_field_fn(state: &State<'_, '_>) -> Value {
    let token = state
        .lookup("kxed")
        .and_then(|kxed| kxed.get_attr("csrf_token").ok())
        .and_then(|val| val.as_str().map(str::to_owned))
        .filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Value::from("");
    };
    let escaped = escape_html_attr(&token);
    Value::from_safe_string(format!(
        r#"<input type="hidden" name="_csrf" value="{escaped}">"#
    ))
}

fn escape_html_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 桥接 `AppCtx::route_url` 生成命名路由相对路径；未通过 `AppCtx` 渲染或路由/参数无效时返回清晰错误。
fn route_fn(name: &str, params: Option<Value>) -> Result<String, minijinja::Error> {
    let owned_params = extract_route_params(name, params)?;
    let refs: Vec<(&str, &str)> = owned_params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    with_current_render(|runtime| {
        let Some(runtime) = runtime else {
            return Err(minijinja::Error::new(
                ErrorKind::InvalidOperation,
                format!("route({name:?}) requires rendering through AppCtx"),
            ));
        };
        runtime.ctx.route_url(name, &refs).map_err(|error| {
            minijinja::Error::new(
                ErrorKind::InvalidOperation,
                format!("route({name:?}) failed: {error}"),
            )
        })
    })
}

fn extract_route_params(
    name: &str,
    params: Option<Value>,
) -> Result<Vec<(String, String)>, minijinja::Error> {
    let Some(value) = params else {
        return Ok(Vec::new());
    };
    if value.is_undefined() || value.is_none() {
        return Ok(Vec::new());
    }
    if value.kind() != ValueKind::Map {
        return Err(minijinja::Error::new(
            ErrorKind::InvalidOperation,
            format!("route({name:?}) params must be a mapping"),
        ));
    }
    let mut pairs = Vec::new();
    for key in value.try_iter()? {
        let val = value.get_item(&key)?;
        if val.is_undefined() || val.is_none() {
            continue;
        }
        pairs.push((key.to_string(), val.to_string()));
    }
    Ok(pairs)
}

/// 桥接 `AssetManifest` 生成带 `?h=<8hex>` 内容指纹的静态资源 URL；未配置或未命中时安全原样返回。
fn asset_url_fn(path: &str) -> String {
    asset_url_with_fallback(path, None)
}

pub(crate) fn asset_url_with_fallback(
    path: &str,
    fallback: Option<&kxed_core::AssetManifest>,
) -> String {
    let resolved = with_current_render(|runtime| {
        runtime
            .and_then(|rt| rt.ctx.state::<kxed_core::AssetManifest>())
            .and_then(|manifest| manifest.fingerprint(path).map(|_| manifest.url(path)))
    });
    if let Some(url) = resolved {
        return url;
    }
    match fallback {
        Some(manifest) => manifest.url(path),
        None => path.to_owned(),
    }
}

/// 桥接 `I18n` 分层目录（站点专属词库优先、回退全局目录及 `i18n-db` 动态覆盖层）翻译文案；未注册 `I18nPlugin` 或缺 key 时安全回退原 key。
#[cfg(feature = "i18n")]
fn translate_fn(state: &State<'_, '_>, key: &str, args: Option<Value>) -> String {
    let override_locale = state
        .lookup("kxed")
        .and_then(|kxed| kxed.get_attr("locale").ok())
        .and_then(|val| val.as_str().map(str::to_owned))
        .and_then(|tag| kxed_i18n::Locale::parse(&tag).ok());
    with_current_render(|runtime| {
        let Some(i18n) = runtime.and_then(|rt| rt.i18n.as_ref()) else {
            return key.to_owned();
        };
        let locale = override_locale.as_ref().unwrap_or(&i18n.locale);
        let owned_args = extract_message_args(args);
        if owned_args.is_empty() {
            return crate::i18n::sites::lookup_layered_message(
                &i18n.catalog,
                i18n.site_catalog.as_deref(),
                locale,
                &i18n.fallback_locale,
                key,
                &[],
            );
        }
        let arg_refs: Vec<(&str, kxed_i18n::MessageArg)> = owned_args
            .iter()
            .map(|(name, arg)| (name.as_str(), arg.clone()))
            .collect();
        crate::i18n::sites::lookup_layered_message(
            &i18n.catalog,
            i18n.site_catalog.as_deref(),
            locale,
            &i18n.fallback_locale,
            key,
            &arg_refs,
        )
    })
}

#[cfg(feature = "i18n")]
fn extract_message_args(args: Option<Value>) -> Vec<(String, kxed_i18n::MessageArg)> {
    let Some(value) = args else {
        return Vec::new();
    };
    if value.kind() != ValueKind::Map {
        return Vec::new();
    }
    let Ok(keys) = value.try_iter() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in keys {
        let Ok(val) = value.get_item(&key) else {
            continue;
        };
        if val.is_undefined() || val.is_none() {
            continue;
        }
        let arg = if val.kind() == ValueKind::Number {
            if let Ok(n) = f64::try_from(val.clone()) {
                kxed_i18n::MessageArg::Number(n)
            } else {
                kxed_i18n::MessageArg::Text(val.to_string())
            }
        } else {
            kxed_i18n::MessageArg::Text(val.to_string())
        };
        out.push((key.to_string(), arg));
    }
    out
}

#[cfg(feature = "auth")]
fn is_authenticated_fn(state: &State<'_, '_>) -> bool {
    let from_ctx = state
        .lookup("kxed")
        .and_then(|kxed| kxed.get_attr("user").ok())
        .is_some_and(|user| !user.is_undefined() && !user.is_none());
    from_ctx || with_current_render(|rt| rt.is_some_and(|r| r.ctx.identity().is_some()))
}

#[cfg(feature = "auth")]
fn has_role_fn(state: &State<'_, '_>, role: &str) -> bool {
    let from_grants = with_current_render(|rt| {
        rt.and_then(|r| r.grants.as_ref())
            .is_some_and(|grants| grants.has_role(role))
    });
    if from_grants {
        return true;
    }
    let Some(roles) = state
        .lookup("kxed")
        .and_then(|kxed| kxed.get_attr("user").ok())
        .and_then(|user| user.get_attr("roles").ok())
    else {
        return false;
    };
    let Ok(iter) = roles.try_iter() else {
        return false;
    };
    iter.into_iter()
        .any(|item| item.as_str().is_some_and(|name| name == role))
}

#[cfg(feature = "authz")]
fn has_permission_fn(perm: &str) -> bool {
    with_current_render(|rt| {
        rt.and_then(|r| r.grants.as_ref())
            .is_some_and(|grants| grants.has_permission(perm))
    })
}

/// 基于 `Features` 内存快照执行无阻塞判定；快照尚未加载或未注册 `FeaturesPlugin` 时 fail-closed 返回 `false`。
#[cfg(feature = "features")]
fn feature_enabled_fn(name: &str) -> bool {
    with_current_render(|rt| {
        let Some(rt) = rt else {
            return false;
        };
        let Some(features) = rt.ctx.state::<crate::features::Features>() else {
            return false;
        };
        let scope = rt
            .ctx
            .identity()
            .map(|id| format!("{}:{}", id.guard().as_str(), id.subject()));
        poll_ready_now(features.decide(name, scope.as_deref()))
            .and_then(Result::ok)
            .unwrap_or(false)
    })
}

#[cfg(feature = "features")]
fn poll_ready_now<F: std::future::Future>(future: F) -> Option<F::Output> {
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    let mut pinned = std::pin::pin!(future);
    match pinned.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(output) => Some(output),
        std::task::Poll::Pending => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::templates::Templates;
    use serde_json::json;

    #[test]
    fn csrf_field_escapes_html_attributes_and_is_empty_when_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("form.html"),
            "<form>{{ csrf_field() }}</form>",
        )
        .expect("write template");
        let templates = Templates::fixed(dir.path(), None);

        let empty = templates.render("form.html", json!({})).expect("render");
        assert_eq!(empty.body(), "<form></form>");

        let safe = templates
            .render("form.html", json!({ "kxed": { "csrf_token": "abc123" } }))
            .expect("render");
        assert_eq!(
            safe.body(),
            r#"<form><input type="hidden" name="_csrf" value="abc123"></form>"#
        );

        let xss = templates
            .render(
                "form.html",
                json!({ "kxed": { "csrf_token": r#"" onclick="alert(1)" <script>"# } }),
            )
            .expect("render");
        assert_eq!(
            xss.body(),
            r#"<form><input type="hidden" name="_csrf" value="&quot; onclick=&quot;alert(1)&quot; &lt;script&gt;"></form>"#
        );
    }

    #[test]
    fn route_without_app_ctx_returns_clear_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("link.html"), r#"{{ route("home") }}"#)
            .expect("write template");
        let templates = Templates::fixed(dir.path(), None);
        let error = templates
            .render("link.html", json!({}))
            .expect_err("requires AppCtx");
        assert_eq!(error.status(), kxed_core::StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn asset_url_returns_original_path_when_manifest_is_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("page.html"),
            r#"<link href="{{ asset_url('/static/app.css') }}">"#,
        )
        .expect("write template");
        let templates = Templates::fixed(dir.path(), None);
        let rendered = templates.render("page.html", json!({})).expect("render");
        assert_eq!(
            rendered.body(),
            r#"<link href="&#x2f;static&#x2f;app.css">"#
        );
    }
}
