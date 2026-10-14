use super::{ObjectStoreError, ObjectStores};
use axum::body::Body;
use axum::http::{header, HeaderValue};
use axum::response::Response;
use object_store::path::Path;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

impl ObjectStores {
    /// 把对象作为附件下发：内容经 [`Self::reader`] 分段读出，每段单独受 `timeout` 约束，内存以段为上限。
    /// 响应固定 `application/octet-stream`、`nosniff` 与 `Content-Disposition: attachment`，上传的 HTML 或 SVG 不会在应用的源下渲染。
    /// 对象不存在时返回 `is_not_found` 的错误，转成 `AppErr` 是 404；响应头发出后某段失败，连接中断，客户端得到长度不足的内容。
    pub async fn download(
        &self,
        path: &Path,
        filename: &str,
    ) -> Result<Response, ObjectStoreError> {
        let reader = self.reader(path).await?;
        let size = reader.meta().size;
        let chunks = futures_util::stream::try_unfold(reader, |mut reader| async move {
            Ok::<_, ObjectStoreError>(reader.next_chunk().await?.map(|chunk| (chunk, reader)))
        });
        let mut response = Response::new(Body::from_stream(chunks));
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
        headers.insert(header::CONTENT_DISPOSITION, attachment(filename));
        Ok(response)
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
    use super::attachment;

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
}
