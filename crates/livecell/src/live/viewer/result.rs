use super::Viewer;
use std::sync::{Arc, OnceLock};

const PARAM: &str = "_kxed_result";

impl Viewer {
    pub(crate) fn pending_result(&self) -> Option<Arc<str>> {
        self.result.as_deref()?.get().cloned()
    }

    pub(crate) fn prepare_result(&self) -> bool {
        let Some(scope) = self.result.as_deref() else {
            return true;
        };
        if scope.get().is_none() {
            let Ok(id) = crate::runtime::opaque_token() else {
                return false;
            };
            let _ = scope.set(Arc::from(id));
        }
        true
    }

    pub(crate) fn with_result_from(mut self, command: &Self) -> Self {
        self.result.clone_from(&command.result);
        self
    }

    pub(crate) fn result_redirect(&self, mut url: String) -> String {
        if let Some(id) = self.pending_result() {
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(PARAM);
            url.push('=');
            url.push_str(&id);
        }
        url
    }

    pub(crate) fn with_redirect_result(mut self, query: Option<&str>) -> Self {
        let Some(query) = query.filter(|q| q.contains(PARAM)) else {
            return self;
        };
        if let Some((_, id)) = form_urlencoded::parse(query.trim_start_matches('?').as_bytes())
            .filter(|(key, _)| key == PARAM)
            .last()
            .filter(|(_, id)| id.len() == 32 && id.bytes().all(|ch| ch.is_ascii_hexdigit()))
        {
            self.result = Some(Arc::new(OnceLock::from(Arc::from(id.as_ref()))));
        }
        self
    }
}
