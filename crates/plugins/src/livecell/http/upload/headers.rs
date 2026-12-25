//! 上传请求头解析：凭据、申报长度与百分号编码的文件元数据。

use kxed_core::http::HeaderMap;
use kxed_core::http::header::CONTENT_LENGTH;
use kxed_livecell::UploadCredentials;

pub(crate) fn declared_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<usize>().ok())
}

/// 转存请求与上传共用页面凭据头，没有文件名与类型。
pub(crate) fn import_credentials(headers: &HeaderMap) -> Result<UploadCredentials, ()> {
    page_credentials(headers, "import".to_string(), String::new())
}

pub(crate) fn upload_credentials(headers: &HeaderMap) -> Result<UploadCredentials, ()> {
    let name = percent_decode(required(headers, "x-kxed-upload-name")?)?;
    let content_type = percent_decode(
        headers
            .get("x-kxed-upload-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or(""),
    )?;
    page_credentials(headers, name, content_type)
}

fn page_credentials(
    headers: &HeaderMap,
    name: String,
    content_type: String,
) -> Result<UploadCredentials, ()> {
    let text = |header| required(headers, header);
    Ok(UploadCredentials {
        page: text("x-kxed-page")?.to_string(),
        connection: text("x-kxed-connection")?.to_string(),
        csrf: text("x-kxed-csrf")?.to_string(),
        revision: text("x-kxed-revision")?.parse().map_err(|_| ())?,
        field: percent_decode(text("x-kxed-upload-field")?)?,
        name,
        content_type,
    })
}

fn required<'a>(headers: &'a HeaderMap, name: &'static str) -> Result<&'a str, ()> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .ok_or(())
}

/// header 里的百分号编码必须严格：拒绝 `%zz`、孤立 `%` 及非 UTF-8 字节。
fn percent_decode(value: &str) -> Result<String, ()> {
    kxed_utils::codec::decode_url_component_strict(value).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn malformed_percent_escapes_are_rejected_before_decoding() {
        assert_eq!(
            percent_decode("field%3Aavatar"),
            Ok("field:avatar".to_string())
        );
        assert_eq!(percent_decode("%E4%B8%ad"), Ok("中".to_string()));
        // 上传 header 不可信：截断的转义、非十六进制字符与解不出 UTF-8 的字节整条拒绝，不原样透传。
        for malformed in ["%", "a%", "%2", "%zz", "%2z", "%+f", "%FF"] {
            assert_eq!(percent_decode(malformed), Err(()), "{malformed}");
        }
    }
}
