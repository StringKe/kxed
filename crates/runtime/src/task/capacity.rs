use crate::task::TaskSubmitError;
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

#[derive(Clone)]
pub(crate) struct CapacityPool {
    items: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
    byte_limit: usize,
}

impl CapacityPool {
    pub fn new(items: usize, bytes: usize) -> Self {
        Self {
            items: Arc::new(Semaphore::new(items)),
            bytes: Arc::new(Semaphore::new(bytes)),
            byte_limit: bytes,
        }
    }

    pub fn accepts(&self, bytes: usize) -> bool {
        bytes <= self.byte_limit && u32::try_from(bytes).is_ok()
    }

    pub fn used_items(&self, limit: usize) -> usize {
        limit.saturating_sub(self.items.available_permits())
    }

    pub fn used_bytes(&self) -> usize {
        self.byte_limit
            .saturating_sub(self.bytes.available_permits())
    }

    /// 不等待：额度不足返回 `Ok(None)`，池已关闭返回 `Closed`。
    pub fn try_acquire_raw(&self, bytes: usize) -> Result<Option<CapacityLease>, TaskSubmitError> {
        if !self.accepts(bytes) {
            return Err(TaskSubmitError::TooLarge);
        }
        let count = u32::try_from(bytes).map_err(|_| TaskSubmitError::TooLarge)?;
        let item = match self.items.clone().try_acquire_owned() {
            Ok(item) => item,
            Err(TryAcquireError::NoPermits) => return Ok(None),
            Err(TryAcquireError::Closed) => return Err(TaskSubmitError::Closed),
        };
        let bytes = if count == 0 {
            None
        } else {
            match self.bytes.clone().try_acquire_many_owned(count) {
                Ok(bytes) => Some(bytes),
                Err(TryAcquireError::NoPermits) => return Ok(None),
                Err(TryAcquireError::Closed) => return Err(TaskSubmitError::Closed),
            }
        };
        Ok(Some(CapacityLease {
            _item: item,
            _bytes: bytes,
        }))
    }

    pub async fn acquire_raw(&self, bytes: usize) -> Result<CapacityLease, TaskSubmitError> {
        if !self.accepts(bytes) {
            return Err(TaskSubmitError::TooLarge);
        }
        let count = u32::try_from(bytes).map_err(|_| TaskSubmitError::TooLarge)?;
        let item = self
            .items
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| TaskSubmitError::Closed)?;
        let bytes = if count == 0 {
            None
        } else {
            Some(
                self.bytes
                    .clone()
                    .acquire_many_owned(count)
                    .await
                    .map_err(|_| TaskSubmitError::Closed)?,
            )
        };
        Ok(CapacityLease {
            _item: item,
            _bytes: bytes,
        })
    }
}

pub(crate) struct CapacityLease {
    _item: OwnedSemaphorePermit,
    _bytes: Option<OwnedSemaphorePermit>,
}

#[derive(Clone)]
pub(crate) struct BytePool {
    bytes: Arc<Semaphore>,
    limit: usize,
}

impl BytePool {
    pub fn new(limit: usize) -> Self {
        Self {
            bytes: Arc::new(Semaphore::new(limit)),
            limit,
        }
    }

    pub async fn acquire(&self, bytes: usize) -> Result<ByteLease, TaskSubmitError> {
        if bytes > self.limit {
            return Err(TaskSubmitError::TooLarge);
        }
        let count = u32::try_from(bytes).map_err(|_| TaskSubmitError::TooLarge)?;
        let permit = if count == 0 {
            None
        } else {
            Some(
                self.bytes
                    .clone()
                    .acquire_many_owned(count)
                    .await
                    .map_err(|_| TaskSubmitError::Closed)?,
            )
        };
        Ok(ByteLease(permit))
    }

    pub fn accepts(&self, bytes: usize) -> bool {
        bytes <= self.limit && u32::try_from(bytes).is_ok()
    }

    pub fn try_acquire(&self, bytes: usize) -> Option<ByteLease> {
        if !self.accepts(bytes) {
            return None;
        }
        let permit = self
            .bytes
            .clone()
            .try_acquire_many_owned(u32::try_from(bytes).ok()?)
            .ok()?;
        Some(ByteLease(Some(permit)))
    }
}

pub(crate) struct ByteLease(Option<OwnedSemaphorePermit>);

impl ByteLease {
    pub fn bytes(&self) -> usize {
        self.0.as_ref().map_or(0, OwnedSemaphorePermit::num_permits)
    }

    pub fn merge(&mut self, other: ByteLease) {
        match (&mut self.0, other.0) {
            (Some(permit), Some(other)) => permit.merge(other),
            (slot @ None, other) => *slot = other,
            (Some(_), None) => {}
        }
    }

    pub fn shrink_bytes_to(&mut self, bytes: usize) -> bool {
        let current = self.0.as_ref().map_or(0, OwnedSemaphorePermit::num_permits);
        if bytes > current {
            return false;
        }
        let excess = current - bytes;
        if bytes == 0 {
            self.0.take();
        } else if excess > 0 {
            let _ = self.0.as_mut().and_then(|permit| permit.split(excess));
        }
        true
    }
}

impl CapacityLease {
    pub fn bytes(&self) -> usize {
        self._bytes
            .as_ref()
            .map_or(0, OwnedSemaphorePermit::num_permits)
    }

    pub fn shrink_bytes_to(&mut self, bytes: usize) -> bool {
        let current = self.bytes();
        if bytes > current {
            return false;
        }
        let excess = current - bytes;
        if excess == 0 {
            return true;
        }
        if bytes == 0 {
            self._bytes.take();
            return true;
        }
        self._bytes
            .as_mut()
            .and_then(|permit| permit.split(excess))
            .is_some()
    }
}
