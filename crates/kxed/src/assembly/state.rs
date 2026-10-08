use crate::runtime::Runtime;
use std::sync::Arc;

pub(crate) struct RuntimeViewState {
    pub(crate) runtime: Arc<Runtime>,
}
