use crate::config::valid_request;
use crate::model::build_enforcer;
use crate::AuthorizationConfig;
use casbin::{CachedEnforcer, CoreApi};
use kxed_core::plugin::PluginResult;
use kxed_core::Identity;
use std::error::Error;
use std::fmt::{Display, Formatter};

pub struct AuthorizationService {
    engine: CachedEnforcer,
    paths: PathPolicy,
}

struct PathPolicy {
    rules: Box<[PathRule]>,
}

struct PathRule {
    prefix: Box<str>,
    public: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizationError {
    InvalidRequest,
    EngineUnavailable,
}

impl AuthorizationService {
    pub(crate) async fn build(config: &AuthorizationConfig) -> PluginResult<Self> {
        Ok(Self {
            engine: build_enforcer(config).await?,
            paths: PathPolicy::compile(config),
        })
    }

    pub fn authorize(
        &self,
        identity: &Identity,
        object: &str,
        action: &str,
    ) -> Result<bool, AuthorizationError> {
        let Some(domain) = identity.tenant() else {
            return Ok(false);
        };
        if !valid_request(object, action) {
            return Err(AuthorizationError::InvalidRequest);
        }
        self.engine
            .enforce((identity.subject(), domain, object, action))
            .map_err(|_| AuthorizationError::EngineUnavailable)
    }

    pub fn is_public_path(&self, path: &str) -> bool {
        self.paths.is_public(path)
    }
}

impl PathPolicy {
    fn compile(config: &AuthorizationConfig) -> Self {
        let mut rules = config
            .public_paths
            .iter()
            .map(|path| PathRule {
                prefix: path.as_str().into(),
                public: true,
            })
            .chain(config.protected_paths.iter().map(|path| PathRule {
                prefix: path.as_str().into(),
                public: false,
            }))
            .collect::<Vec<_>>();
        rules.sort_by_key(|rule| std::cmp::Reverse(rule.prefix.len()));
        Self {
            rules: rules.into_boxed_slice(),
        }
    }

    fn is_public(&self, path: &str) -> bool {
        self.rules
            .iter()
            .find(|rule| path_matches(path, &rule.prefix))
            .is_some_and(|rule| rule.public)
    }
}

fn path_matches(path: &str, prefix: &str) -> bool {
    prefix == "/"
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

impl Display for AuthorizationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidRequest => "authorization request is invalid",
            Self::EngineUnavailable => "authorization engine is unavailable",
        })
    }
}

impl Error for AuthorizationError {}
