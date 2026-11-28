use super::TestApp;
use kxed_runtime::event::Event;
use kxed_runtime::fabric::Uid;
use serde::de::DeserializeOwned;

impl TestApp {
    /// 至少一条发布的 `E` 满足 `matches`，否则 panic 并按 JSON 列出全部 `E` 的发布。
    #[track_caller]
    pub fn assert_emitted<E: Event + DeserializeOwned>(&self, matches: impl Fn(&E) -> bool) {
        if !self.emitted::<E>().iter().any(matches) {
            panic!(
                "no {} event matched; recorded: {}",
                E::NAME,
                self.record.describe_emitted(E::NAME)
            );
        }
    }

    #[track_caller]
    pub fn assert_emitted_times<E: Event + DeserializeOwned>(&self, times: usize) {
        let found = self.emitted::<E>().len();
        if found != times {
            panic!(
                "expected {times} {} events, found {found}: {}",
                E::NAME,
                self.record.describe_emitted(E::NAME)
            );
        }
    }

    /// 任何类型的 Event 都没有发布。
    #[track_caller]
    pub fn assert_nothing_emitted(&self) {
        if self.record.has_emitted() {
            panic!(
                "expected no events, recorded: {}",
                self.record.describe_all_emitted()
            );
        }
    }

    /// 投到 `topic` 的 `E` 至少一条满足 `matches`，否则 panic 并按 JSON 列出这个 topic 上全部 `E` 的投递。
    #[track_caller]
    pub fn assert_broadcast<E: Event + DeserializeOwned>(
        &self,
        topic: &str,
        matches: impl Fn(&E) -> bool,
    ) {
        if !self.broadcasts::<E>(topic).iter().any(matches) {
            panic!(
                "no {} broadcast to {topic:?} matched; recorded: {}",
                E::NAME,
                self.record.describe_broadcasts(topic, E::NAME)
            );
        }
    }

    /// 推给 `uid` 的 `E` 至少一条满足 `matches`，否则 panic 并按 JSON 列出推给这个 uid 的全部 `E`。
    #[track_caller]
    pub fn assert_pushed<E: Event + DeserializeOwned>(
        &self,
        uid: impl Into<Uid>,
        matches: impl Fn(&E) -> bool,
    ) {
        let uid = uid.into();
        if !self.pushes::<E>(uid.clone()).iter().any(matches) {
            panic!(
                "no {} push to {:?} matched; recorded: {}",
                E::NAME,
                String::from_utf8_lossy(&uid.0),
                self.record.describe_pushes(&uid, E::NAME)
            );
        }
    }

    #[track_caller]
    pub fn assert_broadcast_times<E: Event + DeserializeOwned>(&self, topic: &str, times: usize) {
        let found = self.broadcasts::<E>(topic).len();
        if found != times {
            panic!(
                "expected {times} {} broadcasts to {topic:?}, found {found}: {}",
                E::NAME,
                self.record.describe_broadcasts(topic, E::NAME)
            );
        }
    }

    #[track_caller]
    pub fn assert_pushed_times<E: Event + DeserializeOwned>(
        &self,
        uid: impl Into<Uid>,
        times: usize,
    ) {
        let uid = uid.into();
        let found = self.pushes::<E>(uid.clone()).len();
        if found != times {
            panic!(
                "expected {times} {} pushes to {:?}, found {found}: {}",
                E::NAME,
                String::from_utf8_lossy(&uid.0),
                self.record.describe_pushes(&uid, E::NAME)
            );
        }
    }

    /// 任何 topic 上都没有任何类型的 broadcast。
    #[track_caller]
    pub fn assert_nothing_broadcast(&self) {
        if self.record.has_broadcast() {
            panic!(
                "expected no broadcasts, recorded: {}",
                self.record.describe_all_delivered(true)
            );
        }
    }

    /// 没有推给任何 uid 的任何类型的 push。
    #[track_caller]
    pub fn assert_nothing_pushed(&self) {
        if self.record.has_pushed() {
            panic!(
                "expected no pushes, recorded: {}",
                self.record.describe_all_delivered(false)
            );
        }
    }
}
