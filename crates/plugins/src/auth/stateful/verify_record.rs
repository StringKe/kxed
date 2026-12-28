use super::{
    AuthError, AuthKind, AuthSessions, AuthStore, ErasedValidator, Impersonation,
    StoredAuthSession, UnavailableCause, now, request_cache, token,
};

impl AuthSessions {
    pub(crate) async fn valid_record(
        &self,
        id: &str,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        if let Some(record) = request_cache::get_valid(&self.guard, id, touch) {
            return Ok(Some(record));
        }
        let Some(record) = self.load_record(id).await? else {
            return Ok(None);
        };
        let valid = self.validate_record(record, touch).await?;
        if let Some(ref record) = valid {
            request_cache::record_valid(&self.guard, record, touch);
        }
        Ok(valid)
    }

    /// 只读一次未过期、未撤销的记录，不调用 validator；授权按 token 收窄时用，身份已由调用方在本次操作里校验过。
    pub(crate) async fn load_record(
        &self,
        id: &str,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        if !token::is_valid_id(id) {
            return Ok(None);
        }
        self.store.load(id, now()?, false).await
    }

    pub(super) async fn validate_record(
        &self,
        record: StoredAuthSession,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        if !self.is_owned_and_valid(&record).await? {
            return Ok(None);
        }
        if record.info.kind == AuthKind::Session {
            #[cfg(feature = "auth-session")]
            if !self.is_cookie_valid(&record).await? {
                return Ok(None);
            }
            #[cfg(not(feature = "auth-session"))]
            return Ok(None);
        }
        self.reread(record, touch).await
    }

    pub(super) async fn is_owned_and_valid(
        &self,
        record: &StoredAuthSession,
    ) -> Result<bool, AuthError> {
        // 两个 guard 误用同一存储 namespace 时，拒绝把另一套用户体系的记录当成本 guard 的身份。
        if record.info.guard != self.guard {
            return Err(AuthError::unavailable_detailed(
                UnavailableCause::ForeignGuard,
                &self.guard,
            ));
        }
        self.is_principal_valid(record).await
    }

    pub(super) async fn reread(
        &self,
        record: StoredAuthSession,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        // 验证器可能执行远程调用，结束后再次读取，避免活动续期让已撤销记录重新生效。
        self.store.load(&record.info.id, now()?, touch).await
    }

    pub(super) async fn is_principal_valid(
        &self,
        record: &StoredAuthSession,
    ) -> Result<bool, AuthError> {
        let check = ErasedValidator::is_valid(&*self.validator, record);
        let valid = tokio::time::timeout(self.config.operation_timeout, check)
            .await
            .map_err(|_| {
                AuthError::unavailable_detailed(UnavailableCause::ValidatorTimeout, &self.guard)
            })??;
        match &record.principal.impersonation {
            Some(impersonation) if valid => {
                let operator = self.parked(impersonation).await?;
                Ok(operator.is_some())
            }
            _ => Ok(valid),
        }
    }

    /// 模拟会话搁置的操作者记录：撤销、过期或操作者停用换戳后返回 `None`；读取时同步推进活动时间以避免闲置过期。
    pub(crate) async fn parked(
        &self,
        impersonation: &Impersonation,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        if !token::is_valid_id(&impersonation.session) {
            return Ok(None);
        }
        let loaded = self.store.load(&impersonation.session, now()?, true);
        let Some(record) = loaded.await? else {
            return Ok(None);
        };
        let owned = record.info.guard == self.guard
            && record.info.kind == AuthKind::Session
            && record.principal.impersonation.is_none()
            && record.principal.subject == impersonation.operator.subject;
        if !owned {
            return Ok(None);
        }
        let check = ErasedValidator::is_valid(&*self.validator, &record);
        let valid = tokio::time::timeout(self.config.operation_timeout, check)
            .await
            .map_err(|_| {
                AuthError::unavailable_detailed(UnavailableCause::ValidatorTimeout, &self.guard)
            })??;
        Ok(valid.then_some(record))
    }
}
