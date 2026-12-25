//! 进程内 GCRA 业务计数表，直接维护理论到达时刻以支持只读 [`RateLimiter::peek`](super::RateLimiter::peek)、原子退回与按键清零。

use super::status::{RateStatus, status, status_raw};
use super::table::Table;
use super::{RateBudget, RateLimitError, RateQuota};
use crate::security::route_rate::keyed_counter::MAX_KEYS;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

const MAX_QUOTAS: usize = 64;

pub(super) struct Limiters {
    quotas: RwLock<HashMap<RateQuota, Arc<Table>>>,
    dynamic_scopes: RwLock<HashMap<String, Arc<Table>>>,
    hash: RandomState,
    origin: Instant,
    capacity: usize,
}

impl Default for Limiters {
    fn default() -> Self {
        Self::with_capacity(MAX_KEYS)
    }
}

impl Limiters {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            quotas: RwLock::default(),
            dynamic_scopes: RwLock::default(),
            hash: RandomState::new(),
            origin: kxed_core::clock::instant(),
            capacity,
        }
    }

    #[cfg(test)]
    pub(super) fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        self.hit(quota, key, 1).map(drop)
    }

    pub(super) fn peek(&self, quota: &RateQuota, key: &str) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.table(quota)?;
        let now = self.now();
        let lead = table.lead(key, now);
        Ok(status(quota, lead))
    }

    pub(super) fn hit(
        &self,
        quota: &RateQuota,
        key: &str,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.table(quota)?;
        let now = self.now();
        let lead = table.hit(quota, key, now, cost)?;
        Ok(status(quota, lead))
    }

    pub(super) fn refund(
        &self,
        quota: &RateQuota,
        key: &str,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.table(quota)?;
        let now = self.now();
        let lead = table.refund(quota, key, now, count);
        Ok(status(quota, lead))
    }

    pub(super) fn clear(&self, quota: &RateQuota, key: &str) {
        let key = self.hash.hash_one(key);
        let table = self
            .quotas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(quota)
            .cloned();
        if let Some(table) = table {
            table.remove(key);
        }
    }

    pub(super) fn peek_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.dynamic_table(scope)?;
        let now = self.now();
        let lead = table.lead(key, now);
        Ok(status_raw(budget.emission(), budget.burst(), lead))
    }

    pub(super) fn hit_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.dynamic_table(scope)?;
        let now = self.now();
        let lead = table.hit_raw(budget.emission(), budget.burst(), key, now, cost)?;
        Ok(status_raw(budget.emission(), budget.burst(), lead))
    }

    pub(super) fn refund_dynamic(
        &self,
        scope: &str,
        key: &str,
        budget: RateBudget,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        let key = self.hash.hash_one(key);
        let table = self.dynamic_table(scope)?;
        let now = self.now();
        let lead = table.refund_raw(budget.emission(), budget.burst(), key, now, count);
        Ok(status_raw(budget.emission(), budget.burst(), lead))
    }

    pub(super) fn clear_dynamic(&self, scope: &str, key: &str) {
        let key = self.hash.hash_one(key);
        let table = self
            .dynamic_scopes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(scope)
            .cloned();
        if let Some(table) = table {
            table.remove(key);
        }
    }

    fn now(&self) -> u64 {
        let elapsed = kxed_core::clock::instant().saturating_duration_since(self.origin);
        u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
    }

    fn table(&self, quota: &RateQuota) -> Result<Arc<Table>, RateLimitError> {
        if let Some(table) = self
            .quotas
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(quota)
        {
            return Ok(table.clone());
        }
        let mut quotas = self.quotas.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(table) = quotas.get(quota) {
            return Ok(table.clone());
        }
        if quotas.len() >= MAX_QUOTAS {
            return Err(RateLimitError::Unavailable);
        }
        let table = Arc::new(Table::new(self.capacity));
        quotas.insert(quota.clone(), table.clone());
        Ok(table)
    }

    fn dynamic_table(&self, scope: &str) -> Result<Arc<Table>, RateLimitError> {
        if let Some(table) = self
            .dynamic_scopes
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(scope)
        {
            return Ok(table.clone());
        }
        let mut scopes = self
            .dynamic_scopes
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(table) = scopes.get(scope) {
            return Ok(table.clone());
        }
        if scopes.len() >= MAX_QUOTAS {
            return Err(RateLimitError::Unavailable);
        }
        let table = Arc::new(Table::new(self.capacity));
        scopes.insert(scope.to_owned(), table.clone());
        Ok(table)
    }
}
