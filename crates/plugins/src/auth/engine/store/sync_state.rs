use kxed_core::auth::AuthzError;

/// 生成标准 UUID v4 格式的权威实例标识。
pub(crate) fn generate_authority_id() -> Result<String, AuthzError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| AuthzError::Unavailable(format!("generate authority_id failed: {err}")))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = const_hex::encode(bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

/// 归一化权威实例标识（忽略纯空白字符串）。
pub(crate) fn normalize_authority_id(id: Option<&str>) -> Option<&str> {
    id.map(str::trim).filter(|value| !value.is_empty())
}

/// 判断是否检测到来自不同 Hub 权威实例的切换（仅双方均携带非空标识且不等时为真）。
#[cfg(feature = "mesh")]
pub(crate) fn is_authority_switched(local: Option<&str>, incoming: Option<&str>) -> bool {
    matches!(
        (
            normalize_authority_id(local),
            normalize_authority_id(incoming)
        ),
        (Some(cur), Some(next)) if cur != next
    )
}

/// 存储层应用 `StoreDelta` 的统一决策分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeltaApplyAction {
    Noop,
    RecordAuthorityOnly,
    Apply,
    RebuildFull,
}

/// 按 `(authority_id, revision, is_full)` 判定存储层应用策略，确保各后端语义一致。
pub(crate) fn classify_delta_apply(
    local_auth: Option<&str>,
    local_rev: u64,
    delta_auth: Option<&str>,
    delta_rev: u64,
    is_full: bool,
) -> Result<DeltaApplyAction, AuthzError> {
    let local = normalize_authority_id(local_auth);
    let incoming = normalize_authority_id(delta_auth);
    match (local, incoming) {
        (Some(cur), Some(next)) if cur != next => {
            if !is_full {
                return Err(AuthzError::Internal(format!(
                    "auth sync authority switched from `{cur}` to `{next}`; full snapshot required"
                )));
            }
            Ok(DeltaApplyAction::RebuildFull)
        }
        (None, Some(_)) => {
            if delta_rev > local_rev {
                Ok(DeltaApplyAction::Apply)
            } else {
                Ok(DeltaApplyAction::RecordAuthorityOnly)
            }
        }
        _ => {
            if delta_rev <= local_rev {
                Ok(DeltaApplyAction::Noop)
            } else {
                Ok(DeltaApplyAction::Apply)
            }
        }
    }
}
