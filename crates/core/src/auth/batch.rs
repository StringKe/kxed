use super::{
    AccessResource, ActionSet, AttrValue, AuthContext, Authorizer, AuthzError, AuthzRequest,
    BoxFuture, ColumnMapping, EntityUid, FilterRequest, PrincipalUid,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 内存目录批量授权请求中的单个候选资源。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchResource {
    pub uid: EntityUid,
    pub attrs: BTreeMap<String, AttrValue>,
}

impl BatchResource {
    pub fn new(uid: EntityUid, attrs: BTreeMap<String, AttrValue>) -> Self {
        Self { uid, attrs }
    }

    pub fn from_resource<R: AccessResource>(resource: &R) -> Result<Self, AuthzError> {
        Ok(Self {
            uid: resource.resource_uid()?,
            attrs: resource.resource_attrs(),
        })
    }

    #[must_use]
    pub fn with_attr(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.into(), value.into());
        self
    }
}

/// 内存目录批量授权请求（同一主体、同一动作、同一资源类型的一批候选资源）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchAuthzRequest {
    pub principal: PrincipalUid,
    pub action: String,
    pub resource_type: String,
    pub column_mappings: Vec<ColumnMapping>,
    pub resources: Vec<BatchResource>,
    pub context: AuthContext,
}

impl BatchAuthzRequest {
    pub fn new(
        principal: PrincipalUid,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        resources: Vec<BatchResource>,
        context: AuthContext,
    ) -> Self {
        Self {
            principal,
            action: action.into(),
            resource_type: resource_type.into(),
            column_mappings: Vec::new(),
            resources,
            context,
        }
    }

    #[must_use]
    pub fn with_column_mappings(mut self, mappings: Vec<ColumnMapping>) -> Self {
        self.column_mappings = mappings;
        self
    }

    pub fn for_resources<A, R>(
        principal: PrincipalUid,
        action: A,
        resources: &[R],
        context: AuthContext,
    ) -> Result<Self, AuthzError>
    where
        A: ActionSet,
        R: AccessResource,
    {
        let mut batch = Vec::with_capacity(resources.len());
        for resource in resources {
            batch.push(BatchResource::from_resource(resource)?);
        }
        Ok(Self {
            principal,
            action: action.action_id().to_owned(),
            resource_type: R::ENTITY_TYPE.to_owned(),
            column_mappings: R::column_mappings(),
            resources: batch,
            context,
        })
    }

    /// 转换为等价的 [`FilterRequest`]（供 TPE 一次编译后在内存中批量求值）。
    pub fn to_filter_request(&self) -> FilterRequest {
        FilterRequest {
            principal: self.principal.clone(),
            action: self.action.clone(),
            resource_type: self.resource_type.clone(),
            column_mappings: self.column_mappings.clone(),
            context: self.context.clone(),
        }
    }
}

pub(super) fn default_authorize_batch<'a, A: Authorizer + ?Sized>(
    authorizer: &'a A,
    request: &'a BatchAuthzRequest,
) -> BoxFuture<'a, Result<Vec<bool>, AuthzError>> {
    Box::pin(async move {
        if request.resources.is_empty() {
            return Ok(Vec::new());
        }
        let filter_req = request.to_filter_request();
        match authorizer.plan_filter(&filter_req).await {
            Ok(plan) => Ok(super::filter::eval_batch_with_plan(
                &plan,
                &request.resources,
                &request.column_mappings,
            )),
            Err(AuthzError::FilterTranslation(_)) => {
                let mut out = Vec::with_capacity(request.resources.len());
                for item in &request.resources {
                    let req = AuthzRequest::new(request.principal.clone(), request.action.clone())
                        .with_resource(item.uid.clone(), item.attrs.clone())
                        .with_context(request.context.clone());
                    let decision = authorizer.inspect(&req).await?.enforce_fail_closed();
                    out.push(decision.is_allowed());
                }
                Ok(out)
            }
            Err(err) => Err(err),
        }
    })
}
