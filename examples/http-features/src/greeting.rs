use kxed::axum::http::StatusCode;
use kxed::axum::response::IntoResponse;
use kxed::plugins::i18n::{MessageArg, RequestLocale};
use kxed::prelude::*;

const ROOMS: [&str; 2] = ["lobby", "kitchen"];

#[derive(Serialize)]
pub(crate) struct Localized {
    locale: String,
    text: String,
}

/// 语言按 `kxed_locale` cookie、`Accept-Language` 的顺序协商；都不在 `i18n.supported` 里时用默认语言。
pub(crate) async fn greeting(locale: RequestLocale) -> Json<Localized> {
    let text = locale.t("greeting");
    Json(Localized {
        locale: locale.locale().to_string(),
        text,
    })
}

/// 请求体是语言标签。只接受 `i18n.supported` 里的语言，写入的 `kxed_locale` cookie 之后优先于 `Accept-Language`。
pub(crate) async fn switch_locale(
    locale: RequestLocale,
    tag: String,
) -> Result<impl IntoResponse, StatusCode> {
    let cookie = locale
        .switch_cookie(tag.trim(), false)
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok((cookie, StatusCode::NO_CONTENT))
}

/// 错误码给程序判断，`message` 给人看，所以只有 `message` 随语言变化。
pub(crate) async fn room(
    locale: RequestLocale,
    Path(room): Path<String>,
) -> Result<Json<Localized>, AppErr> {
    let known = ROOMS.contains(&room.as_str());
    let args = [("room", MessageArg::from(room))];
    if !known {
        let message = locale.t_with("room-not-found", &args);
        return Err(AppErr::new(StatusCode::NOT_FOUND, message).with_code("room_not_found"));
    }
    let text = locale.t_with("room-welcome", &args);
    Ok(Json(Localized {
        locale: locale.locale().to_string(),
        text,
    }))
}
