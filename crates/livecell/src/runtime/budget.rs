use super::{outbound, LivecellRuntime, MountError, RuntimeError, RuntimeInner};
use crate::{
    AssetDescriptor, ClientMessage, CommandError, DecodedMessage, Effect, ProtocolError,
    ServerMessage,
};

const NAVIGATION_ERROR_RESERVE_BYTES: usize = 4096;

impl RuntimeInner {
    pub(super) fn check_html(&self, html: &str) -> Result<(), RuntimeError> {
        let limit = self
            .config
            .max_html_bytes
            .min(crate::MAX_BROWSER_HTML_BYTES);
        if html.len() > limit {
            return Err(RuntimeError::ResourceLimit {
                resource: "html bytes",
                limit,
            });
        }
        Ok(())
    }

    pub(super) fn check_assets(&self, assets: &[AssetDescriptor]) -> Result<(), RuntimeError> {
        outbound::validate_assets(assets, &self.config)
    }

    pub(super) fn check_effect(&self, effect: &Effect) -> Result<(), RuntimeError> {
        outbound::validate_effect(effect, &self.config)
    }

    pub(super) fn check_response(&self, response: &ServerMessage) -> Result<usize, RuntimeError> {
        outbound::validate_response(response, &self.config)
    }

    pub(super) fn check_navigation_response(
        &self,
        response: &ServerMessage,
    ) -> Result<(), RuntimeError> {
        let bytes = self.check_response(response)?;
        if bytes.saturating_add(NAVIGATION_ERROR_RESERVE_BYTES) > self.config.max_response_bytes {
            return Err(RuntimeError::ResourceLimit {
                resource: "navigation response bytes",
                limit: self
                    .config
                    .max_response_bytes
                    .saturating_sub(NAVIGATION_ERROR_RESERVE_BYTES),
            });
        }
        Ok(())
    }

    /// 成功路径只编码一次，交出的字节同时用于去重计长与发送。
    pub(super) fn finalize_command_response(
        &self,
        mut response: ServerMessage,
        operation_count: usize,
    ) -> Result<(ServerMessage, Vec<u8>), RuntimeError> {
        let error = match outbound::encode_response(&response, &self.config) {
            Ok(encoded) => return Ok((response, encoded)),
            Err(error) => error,
        };
        let terminal = match error {
            RuntimeError::ResourceLimit { resource, limit } => {
                CommandError::resource_limit(resource, limit, operation_count)
            }
            RuntimeError::InvalidResponse(field) => CommandError::finalization(
                format!("invalid Livecell response field: {field}"),
                operation_count,
                response.error.take(),
            ),
            RuntimeError::Serialization(message) => CommandError::finalization(
                format!("Livecell response serialization failed: {message}"),
                operation_count,
                response.error.take(),
            ),
            error => return Err(error),
        };
        let recoverable_effects = response
            .effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::Morph { .. } | Effect::Patch { .. } | Effect::Validation { .. }
                )
            })
            .filter(|effect| self.check_effect(effect).is_ok())
            .cloned()
            .collect::<Vec<_>>();
        let recoverable_assets = if self.check_assets(&response.assets).is_ok() {
            response.assets.clone()
        } else {
            Default::default()
        };
        response.returns.clear();
        response.dispatches.clear();
        response.assets.clear();
        response.effects.clear();
        response.error = Some(terminal);
        for effect in recoverable_effects {
            response.effects.push(effect);
            if self.check_response(&response).is_err() {
                response.effects.pop();
            }
        }
        response.assets = recoverable_assets;
        if self.check_response(&response).is_err() {
            response.assets.clear();
        }
        let encoded = outbound::encode_response(&response, &self.config)?;
        Ok((response, encoded))
    }
}

impl LivecellRuntime {
    pub fn config(&self) -> super::LivecellLimits {
        self.inner.config
    }

    pub fn decode_message(&self, bytes: &[u8]) -> Result<ClientMessage, ProtocolError> {
        self.decode_command(bytes).map(DecodedMessage::into_message)
    }

    /// 命令帧用这个入口：解码时的校验与原始长度交给 `handle_decoded`，避免二次校验与计长。
    pub fn decode_command(&self, bytes: &[u8]) -> Result<DecodedMessage, ProtocolError> {
        DecodedMessage::decode(
            bytes,
            self.inner.config.max_request_bytes,
            self.inner.config.max_operations_per_message,
        )
    }

    /// 宿主自行构造的命令按同一限额校验一次并计长。
    pub fn check_command(&self, message: ClientMessage) -> Result<DecodedMessage, ProtocolError> {
        DecodedMessage::check(
            message,
            self.inner.config.max_request_bytes,
            self.inner.config.max_operations_per_message,
        )
    }

    pub fn encode_response(&self, response: &ServerMessage) -> Result<Vec<u8>, RuntimeError> {
        outbound::encode_response(response, &self.inner.config)
    }

    pub fn check_document_html(&self, html: &str) -> Result<(), RuntimeError> {
        self.inner.check_html(html)
    }
}

pub(super) fn mount_limit(error: RuntimeError) -> MountError {
    match error {
        RuntimeError::ResourceLimit { resource, limit } => {
            MountError::ResourceLimit { resource, limit }
        }
        error => MountError::Component(crate::LiveError::internal(error)),
    }
}
