use crate::redis::escape_hash_tag;

pub(super) fn clients_index_key(prefix: &str) -> String {
    format!("{}:clients:all", escape_hash_tag(prefix))
}

pub(super) fn client_key(prefix: &str, client_id: &str) -> String {
    format!(
        "{}:client:{{client:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(client_id),
    )
}

pub(super) fn client_tokens_key(prefix: &str, client_id: &str) -> String {
    format!(
        "{}:client:{{client:{}}}:tokens",
        escape_hash_tag(prefix),
        escape_hash_tag(client_id),
    )
}

pub(super) fn client_consents_key(prefix: &str, client_id: &str) -> String {
    format!(
        "{}:client:{{client:{}}}:consents",
        escape_hash_tag(prefix),
        escape_hash_tag(client_id),
    )
}

pub(super) fn consent_key(prefix: &str, subject: &str, client_id: &str) -> String {
    format!(
        "{}:consent:{{client:{}}}:{}",
        escape_hash_tag(prefix),
        escape_hash_tag(client_id),
        escape_hash_tag(subject),
    )
}

pub(super) fn auth_code_key(prefix: &str, code_hash: &str) -> String {
    format!(
        "{}:code:{{code:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(code_hash),
    )
}

pub(super) fn token_key(prefix: &str, token_hash: &str) -> String {
    format!(
        "{}:tok:{{tok:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(token_hash),
    )
}

pub(super) fn grant_key(prefix: &str, grant_id: &str) -> String {
    format!(
        "{}:grant:{{grant:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(grant_id),
    )
}

pub(super) fn family_key(prefix: &str, family_id: &str) -> String {
    format!(
        "{}:family:{{family:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(family_id),
    )
}

pub(super) fn subject_clients_key(prefix: &str, subject: &str) -> String {
    format!(
        "{}:sub:{{sub:{}}}:clients",
        escape_hash_tag(prefix),
        escape_hash_tag(subject),
    )
}

pub(super) fn sid_clients_key(prefix: &str, subject: &str, sid: &str) -> String {
    format!(
        "{}:sub:{{sub:{}}}:sid:{}:clients",
        escape_hash_tag(prefix),
        escape_hash_tag(subject),
        escape_hash_tag(sid),
    )
}

pub(super) fn device_code_key(prefix: &str, device_code_hash: &str) -> String {
    format!(
        "{}:dev:{{dev:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(device_code_hash),
    )
}

pub(super) fn device_user_code_key(prefix: &str, user_code_hash: &str) -> String {
    format!(
        "{}:dev_usr:{{dev_usr:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(user_code_hash),
    )
}

pub(super) fn logout_key(prefix: &str, jti: &str) -> String {
    format!(
        "{}:logout:{{logout:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(jti),
    )
}

pub(super) fn logout_lease_key(prefix: &str, jti: &str) -> String {
    format!(
        "{}:logout:{{logout:{}}}:lease",
        escape_hash_tag(prefix),
        escape_hash_tag(jti),
    )
}

pub(super) fn logout_pending_index_key(prefix: &str) -> String {
    format!("{}:logout_pending:all", escape_hash_tag(prefix))
}

impl super::RedisOAuthProviderStore {
    pub(super) fn clients_index_key(&self) -> String {
        clients_index_key(&self.key_prefix)
    }

    pub(super) fn client_key(&self, client_id: &str) -> String {
        client_key(&self.key_prefix, client_id)
    }

    pub(super) fn client_tokens_key(&self, client_id: &str) -> String {
        client_tokens_key(&self.key_prefix, client_id)
    }

    pub(super) fn client_consents_key(&self, client_id: &str) -> String {
        client_consents_key(&self.key_prefix, client_id)
    }

    pub(super) fn consent_key(&self, subject: &str, client_id: &str) -> String {
        consent_key(&self.key_prefix, subject, client_id)
    }

    pub(super) fn auth_code_key(&self, code_hash: &str) -> String {
        auth_code_key(&self.key_prefix, code_hash)
    }

    pub(super) fn token_key(&self, token_hash: &str) -> String {
        token_key(&self.key_prefix, token_hash)
    }

    pub(super) fn grant_key(&self, grant_id: &str) -> String {
        grant_key(&self.key_prefix, grant_id)
    }

    pub(super) fn family_key(&self, family_id: &str) -> String {
        family_key(&self.key_prefix, family_id)
    }

    pub(super) fn subject_clients_key(&self, subject: &str) -> String {
        subject_clients_key(&self.key_prefix, subject)
    }

    pub(super) fn sid_clients_key(&self, subject: &str, sid: &str) -> String {
        sid_clients_key(&self.key_prefix, subject, sid)
    }

    pub(super) fn device_code_key(&self, device_code_hash: &str) -> String {
        device_code_key(&self.key_prefix, device_code_hash)
    }

    pub(super) fn device_user_code_key(&self, user_code_hash: &str) -> String {
        device_user_code_key(&self.key_prefix, user_code_hash)
    }

    pub(super) fn logout_key(&self, jti: &str) -> String {
        logout_key(&self.key_prefix, jti)
    }

    pub(super) fn logout_lease_key(&self, jti: &str) -> String {
        logout_lease_key(&self.key_prefix, jti)
    }

    pub(super) fn logout_pending_index_key(&self) -> String {
        logout_pending_index_key(&self.key_prefix)
    }
}
