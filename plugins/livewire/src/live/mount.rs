use super::Viewer;
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct MountContext<'a> {
    path: String,
    route_pattern: Arc<str>,
    params: BTreeMap<String, String>,
    query: Option<String>,
    viewer: &'a Viewer,
    topics: Vec<String>,
}

impl<'a> MountContext<'a> {
    pub(crate) fn new(
        path: &str,
        route_pattern: Arc<str>,
        params: BTreeMap<String, String>,
        query: Option<&str>,
        viewer: &'a Viewer,
    ) -> Self {
        Self {
            path: path.to_string(),
            route_pattern,
            params,
            query: query.map(str::to_string),
            viewer,
            topics: Vec::new(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn route_pattern(&self) -> &str {
        &self.route_pattern
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }

    pub fn params(&self) -> &BTreeMap<String, String> {
        &self.params
    }

    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn viewer(&self) -> &Viewer {
        self.viewer
    }

    pub fn subscribe(&mut self, topic: impl Into<String>) {
        let topic = topic.into();
        if !self.topics.contains(&topic) {
            self.topics.push(topic);
        }
    }

    pub(crate) fn into_topics(self) -> Vec<String> {
        self.topics
    }
}
