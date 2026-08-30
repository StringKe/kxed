#![allow(dead_code)]
use crate::Runtime;
use std::sync::Arc;

pub(crate) struct RuntimeViewState {
    pub(crate) runtime: Arc<Runtime>,
}
