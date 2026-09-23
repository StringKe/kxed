use super::{ResourceContract, ResourceError, ResourceFuture};
use kxed_livecell_sdui::Viewer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceOperation {
    List,
    Create,
    View,
    Update,
    Delete,
}

/// 默认无权限，公开资源也必须由 service 显式授权。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResourceAccess(u8);

impl ResourceAccess {
    pub const fn none() -> Self {
        Self(0)
    }

    pub const fn all() -> Self {
        Self(0b11111)
    }

    pub const fn allow(self, operation: ResourceOperation) -> Self {
        Self(self.0 | (1 << operation as u8))
    }

    pub const fn allows(self, operation: ResourceOperation) -> bool {
        self.0 & (1 << operation as u8) != 0
    }

    pub fn require(self, operation: ResourceOperation) -> Result<Self, ResourceError> {
        if self.allows(operation) {
            Ok(self)
        } else {
            Err(ResourceError::denied("This operation is not allowed"))
        }
    }
}

pub(super) fn authorize<'a, R: ResourceContract>(
    resource: &'a R,
    viewer: &'a Viewer,
    id: Option<&'a R::Id>,
    operation: ResourceOperation,
) -> ResourceFuture<'a, ResourceAccess> {
    Box::pin(async move { resource.access(viewer, id).await?.require(operation) })
}
