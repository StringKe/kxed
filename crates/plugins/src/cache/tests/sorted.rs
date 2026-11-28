use super::primitives::{cache_with, until};
use std::time::Duration;

#[tokio::test]
async fn a_sorted_set_ranks_by_score_then_member() {
    let cache = cache_with(&[]);
    let board = cache.sorted("week:42");
    board.add("b", 10).await.unwrap();
    board.add("a", 10).await.unwrap();
    board.add("c", 30).await.unwrap();
    assert_eq!(
        board.top(2).await.unwrap(),
        vec![("c".to_owned(), 30), ("a".to_owned(), 10)]
    );
    assert_eq!(board.rank("b").await.unwrap(), Some(2));
    assert_eq!(board.score("c").await.unwrap(), Some(30));
    assert_eq!(board.score("missing").await.unwrap(), None);
    assert!(board.remove("b").await.unwrap());
    assert!(!board.remove("b").await.unwrap());
    assert_eq!(board.top(10).await.unwrap().len(), 2);
}

#[tokio::test]
async fn increment_starts_from_zero() {
    let cache = cache_with(&[]);
    let board = cache.sorted("scores");
    assert_eq!(board.incr("a", 5).await.unwrap(), 5);
    assert_eq!(board.incr("a", -2).await.unwrap(), 3);
    assert_eq!(board.score("a").await.unwrap(), Some(3));
}

#[tokio::test]
async fn expire_removes_the_whole_set() {
    let cache = cache_with(&[]);
    let board = cache.sorted("brief");
    board.add("a", 1).await.unwrap();
    assert!(board.expire(Duration::from_millis(50)).await.unwrap());
    until("the sorted set to expire", async || {
        board.score("a").await.unwrap().is_none()
    })
    .await;
}

#[tokio::test]
async fn groups_and_names_are_separate_sets() {
    let cache = cache_with(&[]);
    cache.sorted_in("g1", "a").add("x", 1).await.unwrap();
    cache.sorted_in("g2", "a").add("x", 2).await.unwrap();
    assert_eq!(
        cache.sorted_in("g1", "a").score("x").await.unwrap(),
        Some(1)
    );
    assert_eq!(
        cache.sorted_in("g2", "a").score("x").await.unwrap(),
        Some(2)
    );
}
