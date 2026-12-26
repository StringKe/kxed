//! 资源表单字段变化处理钩子，与 `ResourceContract::form_change` 合一声明，编译期防止漏报联动。

use super::super::ResourceError;
use crate::sdui::{FieldChange, FormChangeCtx as ChangeCtx, Viewer};
use std::future::Future;
use std::pin::Pin;

pub trait FormChangeHandler: Send + Sync {
    fn on_form_change<'a>(
        &'a self,
        viewer: &'a Viewer,
        change: &'a FieldChange,
        form: &'a mut ChangeCtx<'_, '_>,
    ) -> Pin<Box<dyn Future<Output = Result<(), ResourceError>> + Send + 'a>>;
}
