use super::Viewer;
use kxed_core::auth::{
    AccessResource, ActionSet, AuthzError, BatchAuthzRequest, BatchResource, ColumnMapping,
};

impl Viewer {
    /// 批量判定当前访问者对一批内存资源的权限，返回与输入等长的允许布尔向量。
    pub async fn authorize_batch(
        &self,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        resources: Vec<BatchResource>,
    ) -> Result<Vec<bool>, AuthzError> {
        self.authorize_batch_with_mappings(action, resource_type, Vec::new(), resources)
            .await
    }

    /// 携带显式 [`ColumnMapping`] 执行批量内存资源授权判定（当策略列映射名与属性名不同时使用）。
    pub async fn authorize_batch_with_mappings(
        &self,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        column_mappings: Vec<ColumnMapping>,
        resources: Vec<BatchResource>,
    ) -> Result<Vec<bool>, AuthzError> {
        let principal = self.principal().ok_or(AuthzError::Unauthenticated)?;
        let authorizer = self
            .authorizer
            .as_ref()
            .ok_or(AuthzError::AuthorizerNotRegistered)?;
        if resources.is_empty() {
            return Ok(Vec::new());
        }
        let request = BatchAuthzRequest::new(
            principal,
            action,
            resource_type,
            resources,
            self.auth_context(),
        )
        .with_column_mappings(column_mappings);
        authorizer.authorize_batch(&request).await
    }

    /// 对内存目录列表按映射闭包执行批量授权过滤，返回允许的子集并保持原始顺序。
    pub async fn filter_items<T>(
        &self,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        items: Vec<T>,
        to_resource: impl Fn(&T) -> Result<BatchResource, AuthzError>,
    ) -> Result<Vec<T>, AuthzError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let mut resources = Vec::with_capacity(items.len());
        for item in &items {
            resources.push(to_resource(item)?);
        }
        let allowed = self
            .authorize_batch(action, resource_type, resources)
            .await?;
        Ok(items
            .into_iter()
            .zip(allowed)
            .filter_map(|(item, ok)| ok.then_some(item))
            .collect())
    }

    /// 批量过滤一组强类型 [`AccessResource`]，返回当前访问者有权执行 `action` 的子集（保持原始顺序）。
    pub async fn filter_resources<R, A>(
        &self,
        action: A,
        resources: impl IntoIterator<Item = R>,
    ) -> Result<Vec<R>, AuthzError>
    where
        R: AccessResource,
        A: ActionSet,
    {
        let items: Vec<R> = resources.into_iter().collect();
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let principal = self.principal().ok_or(AuthzError::Unauthenticated)?;
        let authorizer = self
            .authorizer
            .as_ref()
            .ok_or(AuthzError::AuthorizerNotRegistered)?;
        let request =
            BatchAuthzRequest::for_resources(principal, action, &items, self.auth_context())?;
        let allowed = authorizer.authorize_batch(&request).await?;
        Ok(items
            .into_iter()
            .zip(allowed)
            .filter_map(|(item, ok)| ok.then_some(item))
            .collect())
    }

    /// 批量过滤强类型 [`AccessResource`] 切片，返回当前访问者有权执行 `action` 的引用子集（保持原始顺序）。
    pub async fn filter_resource_refs<'a, R, A>(
        &self,
        action: A,
        resources: &'a [R],
    ) -> Result<Vec<&'a R>, AuthzError>
    where
        R: AccessResource,
        A: ActionSet,
    {
        if resources.is_empty() {
            return Ok(Vec::new());
        }
        let principal = self.principal().ok_or(AuthzError::Unauthenticated)?;
        let authorizer = self
            .authorizer
            .as_ref()
            .ok_or(AuthzError::AuthorizerNotRegistered)?;
        let request =
            BatchAuthzRequest::for_resources(principal, action, resources, self.auth_context())?;
        let allowed = authorizer.authorize_batch(&request).await?;
        Ok(resources
            .iter()
            .zip(allowed)
            .filter_map(|(item, ok)| ok.then_some(item))
            .collect())
    }
}
