use super::cluster::kube;
use anyhow::{Context, Result};
use serde_json::Value;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

#[derive(Clone)]
pub struct Event {
    pub seen: Instant,
    pub kind: String,
    pub object: Value,
}

/// 旧 Pod 被删除后对象就不存在了，退出码与终止时刻只能在 rollout 之前开始的 watch 里拿到。
pub struct Watch {
    child: Child,
    events: Arc<Mutex<Vec<Event>>>,
    reader: Option<JoinHandle<()>>,
}

impl Watch {
    pub fn start(resource: &str, selector: &str) -> Result<Self> {
        let mut child = kube()
            .args([
                "get",
                resource,
                "-l",
                selector,
                "--watch",
                "--output-watch-events",
                "-o",
                "json",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| format!("could not start kubectl watch on {resource}"))?;
        let stdout = child.stdout.take().context("kubectl watch has no stdout")?;
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let reader = std::thread::spawn(move || {
            let stream = serde_json::Deserializer::from_reader(stdout).into_iter::<Value>();
            for item in stream {
                let Ok(item) = item else { break };
                let event = Event {
                    seen: Instant::now(),
                    kind: item["type"].as_str().unwrap_or_default().to_owned(),
                    object: item["object"].clone(),
                };
                sink.lock().expect("watch events").push(event);
            }
        });
        Ok(Self {
            child,
            events,
            reader: Some(reader),
        })
    }

    pub fn snapshot(&self) -> Vec<Event> {
        self.events.lock().expect("watch events").clone()
    }

    pub fn finish(mut self) -> Vec<Event> {
        self.stop();
        self.snapshot()
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn name(object: &Value) -> &str {
    object["metadata"]["name"].as_str().unwrap_or_default()
}

pub fn gone(events: &[Event], pod: &str) -> bool {
    events
        .iter()
        .any(|event| name(&event.object) == pod && event.kind == "DELETED")
}

pub fn terminated(pod: &Value) -> Option<&Value> {
    pod["status"]["containerStatuses"]
        .as_array()?
        .iter()
        .find(|status| status["name"] == "app")
        .map(|status| &status["state"]["terminated"])
        .filter(|state| state.is_object())
}

/// 把 Kubernetes 的秒精度 UTC 时间 `YYYY-MM-DDTHH:MM:SSZ` 换成 Unix 秒。
pub fn epoch_seconds(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.split('-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let mut time = time.split(':').map(str::parse::<i64>);
    let (hour, minute, second) = (time.next()?.ok()?, time.next()?.ok()?, time.next()?.ok()?);
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::epoch_seconds;

    #[test]
    fn kubernetes_timestamps_convert_to_unix_seconds() {
        assert_eq!(epoch_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_seconds("2024-02-29T12:34:56Z"), Some(1_709_210_096));
        assert_eq!(epoch_seconds("2026-10-02T00:00:25Z"), Some(1_790_899_225));
        assert_eq!(epoch_seconds("2026-10-02T00:00:25+08:00"), None);
    }
}
