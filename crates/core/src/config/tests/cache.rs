use super::super::{ConfigError, ConfigLoader, ConfigSection};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

static VALIDATIONS: AtomicUsize = AtomicUsize::new(0);

#[derive(Deserialize)]
struct ConcurrentConfig {
    value: usize,
}

impl ConfigSection for ConcurrentConfig {
    const NAMESPACE: &'static str = "concurrent";

    fn defaults() -> Value {
        json!({"value": 17})
    }

    fn validate(&self) -> Result<(), ConfigError> {
        VALIDATIONS.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

#[test]
fn concurrent_section_reads_share_one_validated_instance() {
    VALIDATIONS.store(0, Ordering::Release);
    let repository = Arc::new(ConfigLoader::testing().load().unwrap());
    let barrier = Arc::new(Barrier::new(16));
    let readers = (0..16)
        .map(|_| {
            let repository = repository.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                repository.config::<ConcurrentConfig>().unwrap()
            })
        })
        .collect::<Vec<_>>();
    let sections = readers
        .into_iter()
        .map(|reader| reader.join().unwrap())
        .collect::<Vec<_>>();

    assert!(sections.iter().all(|section| section.value == 17));
    assert!(
        sections
            .iter()
            .all(|section| Arc::ptr_eq(section, &sections[0]))
    );
    assert_eq!(VALIDATIONS.load(Ordering::Acquire), 1);
}
