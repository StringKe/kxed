use super::*;
use crate::{UploadRequest, UploadedFile};

#[derive(Clone, Debug)]
pub struct UploadCredentials {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub revision: u64,
    pub field: String,
    pub name: String,
    pub content_type: String,
}

impl LivewireRuntime {
    pub async fn upload(
        &self,
        credentials: UploadCredentials,
        bytes: Vec<u8>,
        viewer: &Viewer,
    ) -> Result<UploadedFile, RuntimeError> {
        validate_upload(
            &credentials,
            bytes.len(),
            self.inner.config.max_upload_bytes,
        )?;
        let page = self
            .inner
            .pages
            .lock()
            .expect("Livewire pages")
            .get(&credentials.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        {
            let state = page.lock().await;
            verify(&state, &credentials, viewer)?;
            self.inner.touch_page(&state.session, &credentials.page)?;
        }
        let handler = self
            .inner
            .upload_handler
            .lock()
            .expect("Livewire upload handler")
            .clone()
            .ok_or(RuntimeError::UploadUnavailable)?;
        let uploaded = handler
            .upload(UploadRequest {
                page: credentials.page.clone(),
                field: credentials.field.clone(),
                name: credentials.name.clone(),
                content_type: credentials.content_type.clone(),
                bytes,
                viewer: viewer.clone(),
            })
            .await
            .map_err(RuntimeError::Upload)?;
        validate_result(&uploaded)?;
        let registered = self
            .inner
            .pages
            .lock()
            .expect("Livewire pages")
            .get(&credentials.page)
            .is_some_and(|current| Arc::ptr_eq(current, &page));
        if !registered {
            return Err(RuntimeError::PageNotFound);
        }
        let state = page.lock().await;
        verify(&state, &credentials, viewer)?;
        Ok(uploaded)
    }
}

fn verify(
    state: &PageState,
    credentials: &UploadCredentials,
    viewer: &Viewer,
) -> Result<(), RuntimeError> {
    if state.connection != credentials.connection
        || state.csrf != credentials.csrf
        || &state.viewer != viewer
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

fn validate_upload(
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

fn validate_result(uploaded: &UploadedFile) -> Result<(), RuntimeError> {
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
