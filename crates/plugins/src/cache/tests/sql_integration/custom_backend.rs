use crate::cache::{Cache, CacheLocality, CachePlugin, CacheScope};
use kxed_core::testing::PluginHarness;

#[tokio::test]
async fn cache_plugin_with_custom_backend_runs_without_database_or_redis() {
    use crate::cache::{CacheBackend, CacheError, CacheFuture, CacheKey, CacheValue};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Default)]
    struct MemoryBackend {
        values: Mutex<HashMap<String, CacheValue>>,
        counters: Mutex<HashMap<String, i64>>,
        locks: Mutex<HashMap<String, String>>,
        sorted: Mutex<HashMap<String, HashMap<String, i64>>>,
    }

    impl CacheBackend for MemoryBackend {
        fn get<'a>(
            &'a self,
            key: &'a str,
        ) -> CacheFuture<'a, Result<Option<CacheValue>, CacheError>> {
            Box::pin(async move { Ok(self.values.lock().unwrap().get(key).cloned()) })
        }

        fn insert<'a>(
            &'a self,
            key: CacheKey,
            value: CacheValue,
            _ttl: Option<Duration>,
        ) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.values.lock().unwrap().insert(key.to_string(), value);
                Ok(())
            })
        }

        fn insert_if_absent<'a>(
            &'a self,
            key: CacheKey,
            value: CacheValue,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.values.lock().unwrap();
                if map.contains_key(key.as_ref()) {
                    return Ok(false);
                }
                map.insert(key.to_string(), value);
                Ok(true)
            })
        }

        fn increment<'a>(
            &'a self,
            key: CacheKey,
            delta: i64,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<i64, CacheError>> {
            Box::pin(async move {
                let mut map = self.counters.lock().unwrap();
                let entry = map.entry(key.to_string()).or_insert(0);
                *entry += delta;
                Ok(*entry)
            })
        }

        fn touch<'a>(
            &'a self,
            key: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move { Ok(self.values.lock().unwrap().contains_key(key)) })
        }

        fn invalidate<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.values.lock().unwrap().remove(key);
                Ok(())
            })
        }

        fn remove_if_equal<'a>(
            &'a self,
            key: &'a str,
            expected: &'a [u8],
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.values.lock().unwrap();
                if map.get(key).is_some_and(|v| v.as_ref() == expected) {
                    map.remove(key);
                    return Ok(true);
                }
                Ok(false)
            })
        }

        fn compare_and_swap<'a>(
            &'a self,
            key: CacheKey,
            expected: Option<&'a [u8]>,
            new: CacheValue,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.values.lock().unwrap();
                let matches = match (map.get(key.as_ref()), expected) {
                    (None, None) => true,
                    (Some(cur), Some(exp)) => cur.as_ref() == exp,
                    _ => false,
                };
                if matches {
                    map.insert(key.to_string(), new);
                    Ok(true)
                } else {
                    Ok(false)
                }
            })
        }

        fn invalidate_all(&self) -> CacheFuture<'_, Result<(), CacheError>> {
            Box::pin(async move {
                self.values.lock().unwrap().clear();
                self.counters.lock().unwrap().clear();
                Ok(())
            })
        }

        fn lock<'a>(
            &'a self,
            key: CacheKey,
            owner: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.locks.lock().unwrap();
                if map.contains_key(key.as_ref()) {
                    return Ok(false);
                }
                map.insert(key.to_string(), owner.to_owned());
                Ok(true)
            })
        }

        fn renew<'a>(
            &'a self,
            key: &'a str,
            owner: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .locks
                    .lock()
                    .unwrap()
                    .get(key)
                    .is_some_and(|cur| cur == owner))
            })
        }

        fn unlock<'a>(
            &'a self,
            key: &'a str,
            owner: &'a str,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                let mut map = self.locks.lock().unwrap();
                if map.get(key).is_some_and(|cur| cur == owner) {
                    map.remove(key);
                    return Ok(true);
                }
                Ok(false)
            })
        }

        fn sorted_add<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
            score: i64,
        ) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.sorted
                    .lock()
                    .unwrap()
                    .entry(key.to_owned())
                    .or_default()
                    .insert(member.to_owned(), score);
                Ok(())
            })
        }

        fn sorted_incr<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
            delta: i64,
        ) -> CacheFuture<'a, Result<i64, CacheError>> {
            Box::pin(async move {
                let mut map = self.sorted.lock().unwrap();
                let entry = map
                    .entry(key.to_owned())
                    .or_default()
                    .entry(member.to_owned())
                    .or_insert(0);
                *entry += delta;
                Ok(*entry)
            })
        }

        fn sorted_top<'a>(
            &'a self,
            key: &'a str,
            n: usize,
        ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
            Box::pin(async move {
                let mut items: Vec<(String, i64)> = self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
                items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                items.truncate(n);
                Ok(items)
            })
        }

        fn sorted_rank<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
        ) -> CacheFuture<'a, Result<Option<usize>, CacheError>> {
            Box::pin(async move {
                let mut items: Vec<(String, i64)> = self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
                items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                Ok(items.iter().position(|(m, _)| m == member))
            })
        }

        fn sorted_score<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
        ) -> CacheFuture<'a, Result<Option<i64>, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .and_then(|m| m.get(member).copied()))
            })
        }

        fn sorted_remove<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .sorted
                    .lock()
                    .unwrap()
                    .get_mut(key)
                    .is_some_and(|m| m.remove(member).is_some()))
            })
        }

        fn sorted_expire<'a>(
            &'a self,
            key: &'a str,
            _ttl: Duration,
        ) -> CacheFuture<'a, Result<bool, CacheError>> {
            Box::pin(async move { Ok(self.sorted.lock().unwrap().contains_key(key)) })
        }

        fn sorted_clear<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                self.sorted.lock().unwrap().remove(key);
                Ok(())
            })
        }

        fn sorted_len<'a>(&'a self, key: &'a str) -> CacheFuture<'a, Result<u64, CacheError>> {
            Box::pin(async move {
                Ok(self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map_or(0, |m| m.len() as u64))
            })
        }

        fn sorted_range<'a>(
            &'a self,
            key: &'a str,
            offset: usize,
            limit: usize,
        ) -> CacheFuture<'a, Result<Vec<(String, i64)>, CacheError>> {
            Box::pin(async move {
                if limit == 0 {
                    return Ok(Vec::new());
                }
                let mut items: Vec<(String, i64)> = self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
                items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                Ok(items.into_iter().skip(offset).take(limit).collect())
            })
        }

        fn sorted_add_many<'a>(
            &'a self,
            key: &'a str,
            entries: &'a [(String, i64)],
        ) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                if entries.is_empty() {
                    return Ok(());
                }
                let mut map = self.sorted.lock().unwrap();
                let set = map.entry(key.to_owned()).or_default();
                for (member, score) in entries {
                    set.insert(member.clone(), *score);
                }
                Ok(())
            })
        }

        fn sorted_replace_all<'a>(
            &'a self,
            key: &'a str,
            entries: &'a [(String, i64)],
            _ttl: Option<Duration>,
        ) -> CacheFuture<'a, Result<(), CacheError>> {
            Box::pin(async move {
                let mut map = self.sorted.lock().unwrap();
                if entries.is_empty() {
                    map.remove(key);
                } else {
                    let mut next = HashMap::new();
                    for (member, score) in entries {
                        next.insert(member.clone(), *score);
                    }
                    map.insert(key.to_owned(), next);
                }
                Ok(())
            })
        }

        fn sorted_around<'a>(
            &'a self,
            key: &'a str,
            member: &'a str,
            radius: usize,
        ) -> CacheFuture<'a, Result<Option<Vec<(u64, String, i64)>>, CacheError>> {
            Box::pin(async move {
                let mut items: Vec<(String, i64)> = self
                    .sorted
                    .lock()
                    .unwrap()
                    .get(key)
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
                items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let Some(rank) = items.iter().position(|(m, _)| m == member) else {
                    return Ok(None);
                };
                let start = rank.saturating_sub(radius);
                let end = rank.saturating_add(radius).min(items.len() - 1);
                Ok(Some(
                    items[start..=end]
                        .iter()
                        .enumerate()
                        .map(|(i, (m, s))| ((start + i + 1) as u64, m.clone(), *s))
                        .collect(),
                ))
            })
        }
    }

    let backend = Arc::new(MemoryBackend::default());
    let mut running = PluginHarness::new()
        .plugin(CachePlugin::new().with_backend(backend))
        .boot()
        .await
        .unwrap();

    assert_eq!(
        running.require_state::<CacheScope>().unwrap().locality(),
        CacheLocality::Shared
    );
    let cache = running.require_state::<Cache>().unwrap();
    cache.insert("greeting", &b"hello"[..]).await.unwrap();
    assert_eq!(
        cache.get("greeting").await.unwrap().as_deref(),
        Some(&b"hello"[..])
    );
    assert!(
        cache
            .compare_and_swap(
                "greeting",
                Some(&b"hello"[..]),
                &b"world"[..],
                Duration::from_secs(10)
            )
            .await
            .unwrap()
    );
    assert_eq!(
        cache
            .increment("hits", 2, Duration::from_secs(10))
            .await
            .unwrap(),
        2
    );
    let lock = cache
        .try_lock("job:1", Duration::from_secs(10))
        .await
        .unwrap()
        .expect("lock acquired");
    assert!(lock.renew(Duration::from_secs(20)).await.unwrap());
    assert!(lock.release().await.unwrap());

    let board = cache.sorted("scores");
    board.add("a", 10).await.unwrap();
    board.incr("b", 25).await.unwrap();
    assert_eq!(board.rank("b").await.unwrap(), Some(0));
    assert_eq!(board.score("a").await.unwrap(), Some(10));

    running.shutdown().await.unwrap();
}
