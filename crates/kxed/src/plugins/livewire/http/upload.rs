use super::super::{runtime_error_response, viewer};
use crate::AppCtx;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_livewire::{LivewireRuntime, UploadCredentials};

pub(super) async fn upload(
    runtime: &LivewireRuntime,
    ctx: AppCtx,
    request: Request,
) -> axum::response::Response {
    let headers = request.headers();
    let credentials = match upload_credentials(headers) {
        Ok(credentials) => credentials,
        Err(()) => return runtime_error_response(kxed_livewire::RuntimeError::InvalidUpload),
    };
    let limit = runtime.config().max_upload_bytes;
    let bytes = match axum::body::to_bytes(request.into_body(), limit).await {
        Ok(bytes) => bytes.to_vec(),
        Err(_) => {
            return runtime_error_response(kxed_livewire::RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit,
            })
        }
    };
    let identity = ctx.identity();
    match runtime
        .upload(credentials, bytes, &viewer(identity.as_deref()))
        .await
    {
        Ok(uploaded) => (StatusCode::OK, axum::Json(uploaded)).into_response(),
        Err(error) => runtime_error_response(error),
    }
}

fn upload_credentials(headers: &axum::http::HeaderMap) -> Result<UploadCredentials, ()> {
    let text = |name: &'static str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .ok_or(())
    };
    Ok(UploadCredentials {
        page: text("x-kxed-page")?.to_string(),
        connection: text("x-kxed-connection")?.to_string(),
        csrf: text("x-kxed-csrf")?.to_string(),
        revision: text("x-kxed-revision")?.parse().map_err(|_| ())?,
        field: percent_decode(text("x-kxed-upload-field")?)?,
        name: percent_decode(text("x-kxed-upload-name")?)?,
        content_type: percent_decode(
            headers
                .get("x-kxed-upload-type")
                .and_then(|value| value.to_str().ok())
                .unwrap_or(""),
        )?,
    })
}

fn percent_decode(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let high = hex(bytes[index + 1]).ok_or(())?;
            let low = hex(bytes[index + 2]).ok_or(())?;
            output.push(high * 16 + low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| ())
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
