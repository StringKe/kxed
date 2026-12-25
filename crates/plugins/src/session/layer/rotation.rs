use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::CookieKeys;
use crate::session::{CSRF_HEADER, Session, SessionError};
use cookie::{Cookie, CookieJar, Key, SameSite};
use kxed_core::http::header::COOKIE;
use kxed_core::http::{HeaderMap, HeaderValue};
use std::cell::Cell;
use time::OffsetDateTime;
use tower_sessions_core::Expiry;
use tower_sessions_core::session::Id;

tokio::task_local! {
    /// [`cycle_id_keep_old`] 作用域内暂缓删除的轮换前会话 ID。
    static DEFERRED_DELETE: Cell<Option<Id>>;
}

pub(crate) fn defer_delete(id: &Id) -> bool {
    DEFERRED_DELETE
        .try_with(|deferred| deferred.set(Some(*id)))
        .is_ok()
}

/// 轮换生成新会话 ID 但保留存储中的轮换前记录，并返回轮换前 ID 供调用方在新记录落库及关联状态迁移完成后通过 [`crate::session::SessionReader::delete`] 清理。
/// 请求尚未建立已持久化记录时返回 `Ok(None)`。
pub async fn cycle_id_keep_old(session: &Session) -> Result<Option<Id>, SessionError> {
    let previous = session.id();
    let (cycled, deferred) = DEFERRED_DELETE
        .scope(Cell::new(None), async {
            let cycled = session.cycle_id().await;
            (cycled, DEFERRED_DELETE.with(Cell::get))
        })
        .await;
    cycled?;
    Ok(deferred.filter(|old| Some(*old) == previous))
}

#[derive(Clone, Copy, Default)]
pub(crate) struct IncomingCookie {
    pub(crate) session_id: Option<Id>,
    pub(crate) had_valid_cookie: bool,
    pub(crate) reissued: bool,
}

/// 存库模式的 Cookie 编解码器：直接基于 `cookie 0.18` `CookieJar::signed/private` 保持 100% 字节线格式兼容，
/// 并支持多密钥平滑轮换、CHIPS `Partitioned` 与补齐完整属性的删除 Cookie。
pub(crate) struct CookieCodec {
    name: String,
    path: String,
    domain: Option<String>,
    same_site: SameSite,
    secure: bool,
    http_only: bool,
    partitioned: bool,
    keys: Option<CookieKeys>,
    always_save: bool,
    default_expiry: Expiry,
}

impl CookieCodec {
    pub(crate) fn from_spec(
        spec: &CookieSpec,
        keys: Option<CookieKeys>,
        always_save: bool,
        default_expiry: Expiry,
    ) -> Self {
        Self {
            name: spec.name.clone(),
            path: spec.path.clone(),
            domain: spec.domain.clone(),
            same_site: spec.same_site.into_cookie(),
            secure: spec.secure,
            http_only: spec.http_only,
            partitioned: spec.partitioned,
            keys,
            always_save,
            default_expiry,
        }
    }

    pub(crate) fn always_save(&self) -> bool {
        self.always_save
    }

    pub(crate) fn default_expiry(&self) -> Expiry {
        self.default_expiry
    }

    pub(crate) fn read_cookie(&self, headers: &HeaderMap) -> IncomingCookie {
        let mut matched: Option<String> = None;
        for header in headers.get_all(COOKIE) {
            for raw_pair in header.as_bytes().split(|&b| b == b';') {
                let Ok(pair) = std::str::from_utf8(raw_pair) else {
                    continue;
                };
                let Ok(parsed) = Cookie::parse_encoded(pair.trim().to_owned()) else {
                    continue;
                };
                if parsed.name() == self.name {
                    matched = Some(parsed.value().to_owned());
                }
            }
        }
        let Some(raw_value) = matched else {
            return IncomingCookie::default();
        };
        let Some((plain, reissued)) = self.unprotect(&raw_value) else {
            return IncomingCookie::default();
        };
        let session_id = plain
            .parse::<Id>()
            .map_err(|err| {
                tracing::warn!(
                    error = %err,
                    "possibly suspicious activity: malformed session id"
                );
            })
            .ok();
        IncomingCookie {
            session_id,
            had_valid_cookie: true,
            reissued,
        }
    }

    fn unprotect(&self, raw_value: &str) -> Option<(String, bool)> {
        let Some(keys) = &self.keys else {
            return Some((raw_value.to_owned(), false));
        };
        if let Some(plain) = open_cookie(&self.name, keys.private, &keys.current, raw_value) {
            return Some((plain, false));
        }
        keys.previous
            .iter()
            .find_map(|key| open_cookie(&self.name, keys.private, key, raw_value))
            .map(|plain| (plain, true))
    }

    pub(crate) fn encode_set_cookie(&self, id: Id, expiry: Option<Expiry>) -> Option<HeaderValue> {
        let mut builder = Cookie::build((self.name.clone(), id.to_string()))
            .http_only(self.http_only)
            .same_site(self.same_site)
            .secure(self.secure)
            .path(self.path.clone());
        if self.partitioned {
            builder = builder.partitioned(true);
        }
        builder = match expiry {
            Some(Expiry::OnInactivity(duration)) => builder.max_age(duration),
            Some(Expiry::AtDateTime(at)) => builder.max_age(at - OffsetDateTime::now_utc()),
            Some(Expiry::OnSessionEnd) | None => builder,
        };
        if let Some(domain) = &self.domain {
            builder = builder.domain(domain.clone());
        }
        let cookie = builder.build();
        let mut jar = CookieJar::new();
        match &self.keys {
            None => jar.add(cookie),
            Some(keys) if keys.private => jar.private_mut(&keys.current).add(cookie),
            Some(keys) => jar.signed_mut(&keys.current).add(cookie),
        }
        let encoded = jar.delta().next()?.to_string();
        HeaderValue::from_str(&encoded).ok()
    }

    /// 构造删除 Cookie：补齐与写入一致的 `SameSite`/`Secure`/`HttpOnly`/`Path`/`Domain`/`Partitioned` 属性，并设置 `Max-Age=0` 与过去时间 `Expires`。
    pub(crate) fn encode_clear_cookie(&self) -> Option<HeaderValue> {
        let mut builder = Cookie::build((self.name.clone(), String::new()))
            .http_only(self.http_only)
            .same_site(self.same_site)
            .secure(self.secure)
            .path(self.path.clone())
            .max_age(time::Duration::ZERO)
            .expires(OffsetDateTime::UNIX_EPOCH);
        if self.partitioned {
            builder = builder.partitioned(true);
        }
        if let Some(domain) = &self.domain {
            builder = builder.domain(domain.clone());
        }
        HeaderValue::from_str(&builder.build().to_string()).ok()
    }
}

fn open_cookie(name: &str, private: bool, key: &Key, value: &str) -> Option<String> {
    let mut jar = CookieJar::new();
    jar.add_original(Cookie::new(name.to_owned(), value.to_owned()));
    let opened = if private {
        jar.private(key).get(name)
    } else {
        jar.signed(key).get(name)
    };
    opened.map(|cookie| cookie.value().to_owned())
}

pub(crate) fn single_csrf_header(headers: &HeaderMap) -> Option<String> {
    let mut values = headers.get_all(CSRF_HEADER).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    first.to_str().ok().map(str::to_owned)
}
