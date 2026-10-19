use super::range::{requested, Requested};
use super::{ObjectReader, ObjectStoreClient, ObjectStoreError};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use object_store::path::Path;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

/// 浏览器内联显示也不会执行脚本的类型；HTML、SVG、`text/xml` 与 `text/plain` 不在其中，SVG 按内容判定为后两者之一。
const INLINE_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "application/pdf",
    "audio/mpeg",
    "audio/ogg",
    "audio/wav",
    "audio/x-wav",
    "audio/webm",
    "video/mp4",
    "video/webm",
    "video/ogg",
];

impl ObjectStoreClient {
    /// 把对象作为附件下发，`request` 是请求头：单段 `Range` 得到 206，起点越界得到 416，其余整段 200。
    /// 响应固定 `application/octet-stream`、`nosniff`、`Content-Security-Policy: sandbox` 与 `Content-Disposition: attachment`，上传的 HTML 或 SVG 不会在应用的源下渲染。
    /// 对象不存在是 404，读缓冲额度不够一个完整段是 `Busy`（503）；响应头发出后某段失败时连接中断，客户端得到长度不足的内容。
    pub async fn download(
        &self,
        path: &Path,
        filename: &str,
        request: &HeaderMap,
    ) -> Result<Response, ObjectStoreError> {
        let reader = self.reader(path).await?;
        let content_type = HeaderValue::from_static("application/octet-stream");
        respond(reader, request, content_type, attachment(filename))
    }

    /// 在页面里直接显示：`content_type` 是图片、PDF、音视频这类白名单类型时按它下发并带 `Content-Disposition: inline`，
    /// 其余类型（含 HTML、SVG、`text/xml` 与 `text/plain`）退回 `application/octet-stream` 加 `attachment`。`nosniff`、CSP `sandbox`、`Range` 与错误同 [`Self::download`]。
    pub async fn inline(
        &self,
        path: &Path,
        content_type: &str,
        request: &HeaderMap,
    ) -> Result<Response, ObjectStoreError> {
        let reader = self.reader(path).await?;
        let (content_type, disposition) = match inline_type(content_type) {
            Some(content_type) => (content_type, HeaderValue::from_static("inline")),
            None => (
                HeaderValue::from_static("application/octet-stream"),
                HeaderValue::from_static("attachment"),
            ),
        };
        respond(reader, request, content_type, disposition)
    }
}

fn inline_type(content_type: &str) -> Option<HeaderValue> {
    let essence = content_type.split(';').next().unwrap_or_default().trim();
    if !INLINE_TYPES
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(essence))
    {
        return None;
    }
    HeaderValue::from_str(content_type.trim()).ok()
}

fn respond(
    reader: ObjectReader,
    request: &HeaderMap,
    content_type: HeaderValue,
    disposition: HeaderValue,
) -> Result<Response, ObjectStoreError> {
    let size = reader.meta().size;
    let e_tag = reader
        .meta()
        .e_tag
        .as_deref()
        .and_then(|tag| HeaderValue::from_str(&quoted(tag)).ok());
    let e_tag_text = e_tag.as_ref().and_then(|tag| tag.to_str().ok());
    let mut response = match requested(request, size, e_tag_text) {
        Requested::Whole => streamed(reader, StatusCode::OK, size)?,
        Requested::Part(range) => {
            let span = format!("{}-{}/{size}", range.start, range.end - 1);
            let length = range.end - range.start;
            let mut response = streamed(
                reader.with_range(range),
                StatusCode::PARTIAL_CONTENT,
                length,
            )?;
            response
                .headers_mut()
                .insert(header::CONTENT_RANGE, content_range(span));
            response
        }
        Requested::Unsatisfiable => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            response
                .headers_mut()
                .insert(header::CONTENT_RANGE, content_range(format!("*/{size}")));
            response
        }
    };
    let satisfied = response.status() != StatusCode::RANGE_NOT_SATISFIABLE;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Some(e_tag) = e_tag {
        headers.insert(header::ETAG, e_tag);
    }
    if satisfied {
        headers.insert(header::CONTENT_TYPE, content_type);
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    Ok(response)
}

fn streamed(
    mut reader: ObjectReader,
    status: StatusCode,
    length: u64,
) -> Result<Response, ObjectStoreError> {
    reader.reserve_first()?;
    let chunks = futures_util::stream::try_unfold(reader, |mut reader| async move {
        Ok::<_, ObjectStoreError>(reader.next_chunk().await?.map(|chunk| (chunk, reader)))
    });
    let mut response = Response::new(Body::from_stream(chunks));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    Ok(response)
}

fn content_range(span: String) -> HeaderValue {
    HeaderValue::from_str(&format!("bytes {span}"))
        .unwrap_or_else(|_| HeaderValue::from_static("bytes */0"))
}

/// 本机目录的 ETag 不带引号，响应头与 `If-Range` 比较都用 RFC 9110 的带引号形式。
fn quoted(tag: &str) -> String {
    if tag.starts_with('"') || tag.starts_with("W/") {
        tag.to_owned()
    } else {
        format!("\"{tag}\"")
    }
}

/// `filename` 给只认 ASCII 的客户端，非 ASCII、引号、反斜杠与控制字符换成 `_`；`filename*`（RFC 6266）保留原名。
fn attachment(filename: &str) -> HeaderValue {
    let fallback: String = filename
        .chars()
        .map(|character| match character {
            ' ' => ' ',
            '"' | '\\' => '_',
            visible if visible.is_ascii_graphic() => visible,
            _ => '_',
        })
        .collect();
    let encoded = utf8_percent_encode(filename, NON_ALPHANUMERIC);
    let value = format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}");
    HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

#[cfg(test)]
mod tests {
    use super::{attachment, inline_type};

    #[test]
    fn non_ascii_and_quoted_names_keep_an_ascii_fallback_and_the_encoded_original() {
        assert_eq!(
            attachment("résumé \"v1\".pdf"),
            "attachment; filename=\"r_sum_ _v1_.pdf\"; filename*=UTF-8''r%C3%A9sum%C3%A9%20%22v1%22%2Epdf"
        );
        assert_eq!(
            attachment("report.csv"),
            "attachment; filename=\"report.csv\"; filename*=UTF-8''report%2Ecsv"
        );
    }

    #[test]
    fn only_listed_types_are_shown_inline_whatever_their_parameters() {
        assert_eq!(inline_type("image/png").unwrap(), "image/png");
        assert_eq!(
            inline_type("Video/MP4; codecs=avc1").unwrap(),
            "Video/MP4; codecs=avc1"
        );
        for refused in [
            "text/html",
            "image/svg+xml",
            "text/xml",
            "text/plain",
            "application/octet-stream",
        ] {
            assert!(inline_type(refused).is_none(), "{refused}");
        }
    }
}
