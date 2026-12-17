use super::compile::{CompiledFilter, CompiledKind, CompiledNode};
use super::{FilterOp, FilterPlan};
use crate::auth::{
    AccessResource, AttrType, AttrValue, AuthzError, BatchResource, ColumnMapping, EntityUid,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvalOutcome {
    Bool(bool),
    Error,
}

trait ColumnSource {
    fn resolve<'a>(
        &'a mut self,
        column: &str,
        expected_entity_type: Option<&str>,
    ) -> Option<Cow<'a, AttrValue>>;

    fn has_value(&mut self, column: &str) -> bool {
        matches!(self.resolve(column, None), Some(v) if !matches!(v.as_ref(), AttrValue::Null))
    }
}

struct ClosureSource<F>(F);

impl<'r, F> ColumnSource for ClosureSource<F>
where
    F: FnMut(&str) -> Option<Cow<'r, AttrValue>>,
{
    fn resolve<'a>(
        &'a mut self,
        column: &str,
        _expected_entity_type: Option<&str>,
    ) -> Option<Cow<'a, AttrValue>> {
        (self.0)(column).map(|v| match v {
            Cow::Borrowed(r) => Cow::Owned(r.clone()),
            Cow::Owned(o) => Cow::Owned(o),
        })
    }
}

struct ResourceColumnLookup<'a> {
    col_to_attr: HashMap<&'a str, &'a str>,
    primary_key_column: &'a str,
    primary_key_is_string: bool,
}

impl<'a> ResourceColumnLookup<'a> {
    fn new(mappings: &'a [ColumnMapping]) -> Self {
        let mut col_to_attr = HashMap::with_capacity(mappings.len());
        let mut primary_key_column = "id";
        let mut primary_key_is_string = false;
        for m in mappings {
            col_to_attr.insert(m.column_name.as_ref(), m.attr_name.as_ref());
            if m.attr_name == "id" {
                primary_key_column = m.column_name.as_ref();
                primary_key_is_string = matches!(m.attr_type, AttrType::String);
            }
        }
        Self {
            col_to_attr,
            primary_key_column,
            primary_key_is_string,
        }
    }
}

struct ResourceSource<'a> {
    uid: &'a EntityUid,
    attrs: &'a BTreeMap<String, AttrValue>,
    lookup: &'a ResourceColumnLookup<'a>,
}

impl ColumnSource for ResourceSource<'_> {
    fn resolve<'a>(
        &'a mut self,
        column: &str,
        expected_entity_type: Option<&str>,
    ) -> Option<Cow<'a, AttrValue>> {
        let attr_name = self
            .lookup
            .col_to_attr
            .get(column)
            .copied()
            .unwrap_or(column);
        let from_attrs = self.attrs.get(attr_name);
        if column == self.lookup.primary_key_column {
            if let Some(expected_ty) = expected_entity_type {
                if expected_ty == self.uid.entity_type()
                    && !matches!(from_attrs, Some(AttrValue::Entity(_)))
                {
                    return Some(Cow::Owned(AttrValue::Entity(self.uid.clone())));
                }
            }
            if from_attrs.is_none() {
                if self.lookup.primary_key_is_string {
                    return Some(Cow::Owned(AttrValue::String(self.uid.id().to_owned())));
                }
                return Some(Cow::Owned(AttrValue::Entity(self.uid.clone())));
            }
        }
        from_attrs.map(Cow::Borrowed)
    }

    fn has_value(&mut self, column: &str) -> bool {
        let attr_name = self
            .lookup
            .col_to_attr
            .get(column)
            .copied()
            .unwrap_or(column);
        match self.attrs.get(attr_name) {
            Some(AttrValue::Null) => false,
            Some(_) => true,
            None => column == self.lookup.primary_key_column,
        }
    }
}

impl CompiledFilter<'_> {
    /// 使用自定义列值回调对单条内存记录求值（缺失属性或类型冲突按 fail-closed 返回 `false`）。
    pub fn matches_with<'r, F>(&self, lookup: F) -> bool
    where
        F: FnMut(&str) -> Option<Cow<'r, AttrValue>>,
    {
        match &self.kind {
            CompiledKind::AllowAll => true,
            CompiledKind::DenyAll => false,
            CompiledKind::Expr(node) => {
                let mut src = ClosureSource(lookup);
                matches!(eval_node(node, &mut src), EvalOutcome::Bool(true))
            }
        }
    }

    /// 按显式 `(EntityUid, attrs)` 与可选 `ColumnMapping` 判定单条内存资源是否允许。
    pub fn matches_attrs(
        &self,
        uid: &EntityUid,
        attrs: &BTreeMap<String, AttrValue>,
        mappings: &[ColumnMapping],
    ) -> bool {
        let lookup = ResourceColumnLookup::new(mappings);
        self.matches_with_lookup(uid, attrs, &lookup)
    }

    fn matches_with_lookup(
        &self,
        uid: &EntityUid,
        attrs: &BTreeMap<String, AttrValue>,
        lookup: &ResourceColumnLookup<'_>,
    ) -> bool {
        match &self.kind {
            CompiledKind::AllowAll => true,
            CompiledKind::DenyAll => false,
            CompiledKind::Expr(node) => {
                let mut src = ResourceSource { uid, attrs, lookup };
                matches!(eval_node(node, &mut src), EvalOutcome::Bool(true))
            }
        }
    }

    /// 判定单条 [`AccessResource`] 实例是否满足本过滤计划。
    pub fn matches_resource<R: AccessResource>(&self, resource: &R) -> Result<bool, AuthzError> {
        if matches!(self.kind, CompiledKind::AllowAll) {
            return Ok(true);
        }
        if matches!(self.kind, CompiledKind::DenyAll) {
            return Ok(false);
        }
        let mappings = R::column_mappings();
        let lookup = ResourceColumnLookup::new(&mappings);
        Ok(self.matches_with_lookup(
            &resource.resource_uid()?,
            &resource.resource_attrs(),
            &lookup,
        ))
    }

    /// 批量过滤一组 [`AccessResource`]，返回允许的子集并保持原始顺序。
    pub fn filter_resources<R: AccessResource>(
        &self,
        resources: impl IntoIterator<Item = R>,
    ) -> Result<Vec<R>, AuthzError> {
        if matches!(self.kind, CompiledKind::AllowAll) {
            return Ok(resources.into_iter().collect());
        }
        if matches!(self.kind, CompiledKind::DenyAll) {
            return Ok(Vec::new());
        }
        let mappings = R::column_mappings();
        let lookup = ResourceColumnLookup::new(&mappings);
        let mut allowed = Vec::new();
        for resource in resources {
            if self.matches_with_lookup(
                &resource.resource_uid()?,
                &resource.resource_attrs(),
                &lookup,
            ) {
                allowed.push(resource);
            }
        }
        Ok(allowed)
    }

    /// 批量过滤 [`AccessResource`] 切片，返回允许的引用子集并保持原始顺序。
    pub fn filter_resource_refs<'r, R: AccessResource>(
        &self,
        resources: &'r [R],
    ) -> Result<Vec<&'r R>, AuthzError> {
        if matches!(self.kind, CompiledKind::AllowAll) {
            return Ok(resources.iter().collect());
        }
        if matches!(self.kind, CompiledKind::DenyAll) {
            return Ok(Vec::new());
        }
        let mappings = R::column_mappings();
        let lookup = ResourceColumnLookup::new(&mappings);
        let mut allowed = Vec::new();
        for resource in resources {
            if self.matches_with_lookup(
                &resource.resource_uid()?,
                &resource.resource_attrs(),
                &lookup,
            ) {
                allowed.push(resource);
            }
        }
        Ok(allowed)
    }
}

pub(crate) fn eval_batch_with_plan(
    plan: &FilterPlan,
    resources: &[BatchResource],
    mappings: &[ColumnMapping],
) -> Vec<bool> {
    match plan {
        FilterPlan::AllowAll => vec![true; resources.len()],
        FilterPlan::DenyAll => vec![false; resources.len()],
        FilterPlan::Filter(_) => {
            let compiled = plan.compile();
            let lookup = ResourceColumnLookup::new(mappings);
            resources
                .iter()
                .map(|item| compiled.matches_with_lookup(&item.uid, &item.attrs, &lookup))
                .collect()
        }
    }
}

fn eval_node<S: ColumnSource>(node: &CompiledNode<'_>, src: &mut S) -> EvalOutcome {
    match node {
        CompiledNode::Const(b) => EvalOutcome::Bool(*b),
        CompiledNode::IsNotNull { column } => EvalOutcome::Bool(src.has_value(column)),
        CompiledNode::Compare { column, op, value } => {
            let expected_ty = match value {
                AttrValue::Entity(target) => Some(target.entity_type()),
                _ => None,
            };
            match src.resolve(column, expected_ty) {
                Some(actual) if !matches!(actual.as_ref(), AttrValue::Null) => {
                    compare_attr_values(actual.as_ref(), *op, value)
                }
                _ => EvalOutcome::Error,
            }
        }
        CompiledNode::In { column, values } => {
            let expected_ty = values.iter().find_map(|v| match v {
                AttrValue::Entity(target) => Some(target.entity_type()),
                _ => None,
            });
            match src.resolve(column, expected_ty) {
                Some(actual) if !matches!(actual.as_ref(), AttrValue::Null) => {
                    eval_in(actual.as_ref(), values)
                }
                _ => EvalOutcome::Error,
            }
        }
        CompiledNode::And(items) => {
            for item in items {
                match eval_node(item, src) {
                    EvalOutcome::Bool(true) => {}
                    other => return other,
                }
            }
            EvalOutcome::Bool(true)
        }
        CompiledNode::Or(items) => {
            for item in items {
                match eval_node(item, src) {
                    EvalOutcome::Bool(false) => {}
                    other => return other,
                }
            }
            EvalOutcome::Bool(false)
        }
        CompiledNode::Not(inner) => match eval_node(inner, src) {
            EvalOutcome::Bool(b) => EvalOutcome::Bool(!b),
            EvalOutcome::Error => EvalOutcome::Error,
        },
    }
}

fn eval_in(actual: &AttrValue, values: &HashSet<&AttrValue>) -> EvalOutcome {
    let Some(sample) = values.iter().next() else {
        return EvalOutcome::Bool(false);
    };
    let same = matches!(
        (actual, *sample),
        (AttrValue::Bool(_), AttrValue::Bool(_))
            | (AttrValue::Int(_), AttrValue::Int(_))
            | (AttrValue::String(_), AttrValue::String(_))
            | (AttrValue::Entity(_), AttrValue::Entity(_))
    );
    if !same {
        return EvalOutcome::Error;
    }
    EvalOutcome::Bool(values.contains(actual))
}

fn compare_attr_values(actual: &AttrValue, op: FilterOp, target: &AttrValue) -> EvalOutcome {
    match (actual, target) {
        (AttrValue::Int(a), AttrValue::Int(b)) => EvalOutcome::Bool(match op {
            FilterOp::Eq => a == b,
            FilterOp::Ne => a != b,
            FilterOp::Lt => a < b,
            FilterOp::Lte => a <= b,
            FilterOp::Gt => a > b,
            FilterOp::Gte => a >= b,
        }),
        (AttrValue::String(a), AttrValue::String(b)) => eq_or_ne(a == b, op),
        (AttrValue::Bool(a), AttrValue::Bool(b)) => eq_or_ne(a == b, op),
        (AttrValue::Entity(a), AttrValue::Entity(b)) => eq_or_ne(a == b, op),
        _ => EvalOutcome::Error,
    }
}

fn eq_or_ne(equal: bool, op: FilterOp) -> EvalOutcome {
    match op {
        FilterOp::Eq => EvalOutcome::Bool(equal),
        FilterOp::Ne => EvalOutcome::Bool(!equal),
        _ => EvalOutcome::Error,
    }
}
