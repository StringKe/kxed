//! 懒加载入口。展开一个未取回子节点的节点时，`TreeState` 在 event 里等待它，render 只读已经取回的节点，因此仍是同步的。

use super::node::TreeNode;
use crate::sdui::{ComponentFuture, Viewer};
use std::fmt;
use std::future::Future;

/// 取某个节点的子节点，实现方写 `async fn load`。`viewer` 是本次事件的可信身份，实现据此表达租户与行级条件。
pub trait TreeLoader: Send + Sync + 'static {
    fn load(
        &self,
        parent: &str,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<TreeNode>, TreeError>> + Send;
}

/// `TreeState` 克隆后共享同一个 loader，返回 `impl Future` 的 trait 不能做成 trait object，经这一层装箱。
pub(crate) trait ErasedTreeLoader: Send + Sync + 'static {
    fn load<'a>(
        &'a self,
        parent: &'a str,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<Vec<TreeNode>, TreeError>>;
}

impl<L: TreeLoader> ErasedTreeLoader for L {
    fn load<'a>(
        &'a self,
        parent: &'a str,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<Vec<TreeNode>, TreeError>> {
        Box::pin(TreeLoader::load(self, parent, viewer))
    }
}

/// 取数失败。文案原样显示在该节点下方，实现自己记录内部错误，再给出不含内部细节的固定文案。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeError {
    message: String,
}

impl TreeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for TreeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TreeError {}

struct ClosureLoader<F> {
    load: F,
}

impl<F, Fut> TreeLoader for ClosureLoader<F>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Vec<TreeNode>, TreeError>> + Send + 'static,
{
    fn load(
        &self,
        parent: &str,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<TreeNode>, TreeError>> + Send {
        (self.load)(parent.to_string(), viewer.clone())
    }
}

/// 把已有的异步查询函数直接包成 `TreeLoader`，闭包收到父节点 id 与 viewer 的副本。
pub fn tree_loader<F, Fut>(load: F) -> impl TreeLoader
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Vec<TreeNode>, TreeError>> + Send + 'static,
{
    ClosureLoader { load }
}
