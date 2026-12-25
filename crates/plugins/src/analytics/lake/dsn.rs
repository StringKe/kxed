use crate::search::SearchError;
use crate::search::http::Auth;
use kxed_utils::url::UrlBuilder;
use percent_encoding::percent_decode_str;

/// 控制台复制的连接串 `lake://user:password@host:443/database?warehouse=name`，解析为 HTTP 端点、认证与会话参数。错误消息不回显连接串与凭据。
pub(crate) struct Endpoint {
    pub(crate) base: String,
    pub(crate) auth: Option<Auth>,
    pub(crate) database: Option<String>,
    pub(crate) warehouse: Option<String>,
    pub(crate) tenant: Option<String>,
    pub(crate) role: Option<String>,
}

pub(crate) fn parse(dsn: &str) -> Result<Endpoint, SearchError> {
    let url = UrlBuilder::parse(dsn).map_err(|_| invalid("lake url is not a valid URL"))?;
    if url.scheme_str() != Some("lake") {
        return Err(invalid("lake url must use the lake:// scheme"));
    }
    let host = url
        .host_str()
        .filter(|host| !host.is_empty())
        .ok_or_else(|| invalid("lake url must name a host"))?;
    let mut endpoint = Endpoint {
        base: String::new(),
        auth: None,
        database: None,
        warehouse: None,
        tenant: None,
        role: None,
    };
    if let Some(user) = url.username_str() {
        endpoint.auth = Some(Auth::Basic {
            user: user.to_owned(),
            password: url.password_str().unwrap_or_default().to_owned(),
        });
    }
    let database = decode(url.path_str().trim_start_matches('/'))?;
    endpoint.database = (!database.is_empty()).then_some(database);
    let mut scheme = "https";
    let raw_query = dsn
        .split_once('#')
        .map_or(dsn, |(before, _)| before)
        .split_once('?')
        .map_or("", |(_, q)| q);
    for part in raw_query.split('&').filter(|part| !part.is_empty()) {
        let (raw_key, raw_value) = part.split_once('=').unwrap_or((part, ""));
        let key = decode(raw_key)?;
        let value = decode(raw_value)?;
        match key.as_str() {
            "warehouse" => endpoint.warehouse = Some(value),
            "tenant" => endpoint.tenant = Some(value),
            "role" => endpoint.role = Some(value),
            "access_token" => endpoint.auth = Some(Auth::Bearer(value)),
            "sslmode" => {
                scheme = match value.as_str() {
                    "disable" => "http",
                    "require" | "enable" => "https",
                    _ => return Err(invalid("lake url sslmode must be disable or require")),
                }
            }
            other => {
                return Err(SearchError::invalid(format!(
                    "lake url parameter {other} is not supported"
                )));
            }
        }
    }
    let port = url
        .port_number()
        .unwrap_or(if scheme == "http" { 80 } else { 443 });
    endpoint.base = format!("{scheme}://{host}:{port}/");
    Ok(endpoint)
}

fn decode(part: &str) -> Result<String, SearchError> {
    percent_decode_str(part)
        .decode_utf8()
        .map(|decoded| decoded.into_owned())
        .map_err(|_| invalid("lake url credentials and database must be valid UTF-8"))
}

fn invalid(message: &'static str) -> SearchError {
    SearchError::invalid(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_dsn_maps_to_https_basic_auth_and_session() {
        let host = "tn.gw.aws-us-east-1.default.tidbcloud.com";
        let dsn = format!("lake://reader:p%40ss@{host}:443/sales?warehouse=wh");
        let endpoint = parse(&dsn).unwrap();
        assert_eq!(endpoint.base, format!("https://{host}:443/"));
        assert!(matches!(
            endpoint.auth,
            Some(Auth::Basic { ref user, ref password }) if user == "reader" && password == "p@ss"
        ));
        assert_eq!(endpoint.database.as_deref(), Some("sales"));
        assert_eq!(endpoint.warehouse.as_deref(), Some("wh"));
    }

    #[test]
    fn options_and_rejections() {
        let dsn = "lake://127.0.0.1:8000?sslmode=disable&access_token=t&role=ro";
        let endpoint = parse(dsn).unwrap();
        assert_eq!(endpoint.base, "http://127.0.0.1:8000/");
        assert!(matches!(endpoint.auth, Some(Auth::Bearer(ref token)) if token == "t"));
        assert_eq!(endpoint.role.as_deref(), Some("ro"));
        assert!(endpoint.database.is_none());
        for bad in [
            "https://host/db",
            "lake:///db",
            "lake://host/db?sslmode=maybe",
            "lake://host/db?unknown=1",
            "not a url",
        ] {
            let error = parse(bad).err().expect(bad);
            assert!(!error.to_string().contains("host/db"), "{error}");
        }
    }
}
