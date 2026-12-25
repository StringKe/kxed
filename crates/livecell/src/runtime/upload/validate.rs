use super::super::{PageState, RuntimeError, credentials::credentials_match};
use super::UploadCredentials;
use crate::{UploadedFile, Viewer};

pub(super) fn verify(
    state: &PageState,
    credentials: &UploadCredentials,
    viewer: &Viewer,
) -> Result<(), RuntimeError> {
    state.ensure_live()?;
    if !credentials_match(
        &state.connection,
        &state.csrf,
        &credentials.connection,
        &credentials.csrf,
    ) || &state.viewer != viewer
    {
        return Err(RuntimeError::Unauthorized);
    }
    if state.revision != credentials.revision {
        return Err(RuntimeError::Revision {
            expected: state.revision,
            actual: credentials.revision,
        });
    }
    Ok(())
}

pub(super) fn validate_upload(
    credentials: &UploadCredentials,
    size: usize,
    limit: usize,
) -> Result<(), RuntimeError> {
    if size > limit {
        return Err(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit,
        });
    }
    if credentials.field.is_empty()
        || credentials.field.len() > 512
        || credentials.name.is_empty()
        || credentials.name.len() > 1024
        || credentials.content_type.len() > 255
        || credentials
            .field
            .bytes()
            .any(|byte| byte.is_ascii_control())
        || credentials.name.bytes().any(|byte| byte.is_ascii_control())
        || credentials
            .content_type
            .bytes()
            .any(|byte| byte.is_ascii_control())
    {
        return Err(RuntimeError::InvalidUpload);
    }
    Ok(())
}

pub(super) fn validate_result(uploaded: &UploadedFile) -> Result<(), RuntimeError> {
    if uploaded.token.is_empty()
        || uploaded.token.len() > 4096
        || uploaded.name.is_empty()
        || uploaded.name.len() > 1024
        || uploaded.content_type.len() > 255
        || uploaded.token.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(RuntimeError::InvalidUpload);
    }
    Ok(())
}
