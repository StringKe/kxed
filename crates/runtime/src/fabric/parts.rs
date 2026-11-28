use crate::fabric::types::{allows_metadata_kind, AskHandlerError, Dest, Envelope, Reject};
use crate::fabric::types::{MAX_METADATA, MAX_PAYLOAD};
use bytes::Bytes;

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct EnvelopeParts {
    envelope: Envelope,
    metadata: Bytes,
}

impl EnvelopeParts {
    pub fn plain(envelope: Envelope) -> Result<Self, Reject> {
        Self::segmented(envelope, Bytes::new())
    }

    pub fn segmented(envelope: Envelope, metadata: Bytes) -> Result<Self, Reject> {
        if envelope.payload.len() > MAX_PAYLOAD
            || matches!(&envelope.dest, Dest::User(uid) if uid.0.len() > u16::MAX as usize)
            || matches!(&envelope.dest, Dest::Topic(topic) if topic.0.len() > u16::MAX as usize)
            || metadata.len() > MAX_METADATA
        {
            return Err(Reject::TooLarge);
        }
        if !metadata.is_empty()
            && (!allows_metadata_kind(envelope.kind)
                || !matches!(envelope.dest, Dest::Local | Dest::Node(_)))
        {
            return Err(Reject::NoRoute);
        }
        Ok(Self { envelope, metadata })
    }

    pub fn envelope(&self) -> &Envelope {
        &self.envelope
    }

    pub fn metadata(&self) -> &Bytes {
        &self.metadata
    }

    pub fn into_parts(self) -> (Envelope, Bytes) {
        (self.envelope, self.metadata)
    }

    pub fn into_envelope(self) -> Envelope {
        self.envelope
    }

    pub(crate) fn envelope_mut(&mut self) -> &mut Envelope {
        &mut self.envelope
    }
}

impl std::ops::Deref for EnvelopeParts {
    type Target = Envelope;

    fn deref(&self) -> &Self::Target {
        &self.envelope
    }
}

#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyParts {
    metadata: Bytes,
    payload: Bytes,
}

impl ReplyParts {
    pub fn plain(payload: Bytes) -> Result<Self, AskHandlerError> {
        Self::segmented(Bytes::new(), payload)
    }

    pub fn segmented(metadata: Bytes, payload: Bytes) -> Result<Self, AskHandlerError> {
        if metadata.len() > MAX_METADATA || payload.len() > MAX_PAYLOAD {
            return Err(AskHandlerError::TooLarge);
        }
        Ok(Self { metadata, payload })
    }

    pub fn metadata(&self) -> &Bytes {
        &self.metadata
    }

    pub fn payload(&self) -> &Bytes {
        &self.payload
    }

    pub fn into_parts(self) -> (Bytes, Bytes) {
        (self.metadata, self.payload)
    }
}
