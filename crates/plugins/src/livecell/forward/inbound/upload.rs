//! owner 侧的转发上传三段：凭据校验挂票据、handler 写完后二次校验、归还票据。

use super::LivecellInbound;
use crate::livecell::forward::failure::InboundFailure;
use crate::livecell::forward::wire::{
    LcHeader, LcReply, LcUploadAuth, LcUploadCommit, LcUploadCredentials, LcUploadRelease,
};
use bytes::Bytes;
use kxed_livecell::UploadCredentials;

impl LivecellInbound {
    pub(super) async fn upload_auth(
        &self,
        header: &LcHeader,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcUploadAuth =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        let credentials = UploadCredentials::from(request.credentials);
        let ticket = if request.direct {
            self.runtime
                .upload_authorize_direct(&credentials, &viewer, Some(request.nonce))
                .await?
        } else if request.import {
            self.runtime
                .upload_authorize_import(&credentials, &viewer, Some(request.nonce))
                .await?
        } else {
            self.runtime
                .upload_authorize_with_nonce(&credentials, &viewer, request.size, request.nonce)
                .await?
        };
        let body = serde_json::to_vec(&serde_json::json!({ "ticket": ticket }))
            .map_err(|_| InboundFailure::Payload)?;
        Ok((
            LcReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::from(body),
        ))
    }

    pub(super) async fn upload_commit(
        &self,
        header: &LcHeader,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcUploadCommit =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        self.runtime
            .upload_commit(request.ticket, &request.uploaded, &viewer)
            .await?;
        Ok((
            LcReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::new(),
        ))
    }

    pub(super) fn upload_release(
        &self,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcUploadRelease =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        self.runtime.upload_release_nonce(&request.nonce);
        Ok((
            LcReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::new(),
        ))
    }
}

impl From<LcUploadCredentials> for UploadCredentials {
    fn from(value: LcUploadCredentials) -> Self {
        Self {
            page: value.page,
            connection: value.connection,
            csrf: value.csrf,
            revision: value.revision,
            field: value.field,
            name: value.name,
            content_type: value.content_type,
        }
    }
}
