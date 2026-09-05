use kxed::{App, MapReduce, MapReduceError, Mapper, RuntimeConfig};
use std::future::Future;
use std::pin::Pin;

fn panic_before_future(_input: u32) -> Pin<Box<dyn Future<Output = Result<u32, String>> + Send>> {
    panic!("mapper panicked before returning its future");
}

fn increment(input: u32) -> Pin<Box<dyn Future<Output = Result<u32, String>> + Send>> {
    Box::pin(async move { Ok(input + 1) })
}

#[tokio::test]
async fn mapper_construction_panic_is_a_typed_failure_and_does_not_break_later_work() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let mapper = Mapper::__new(41_500, "map-reduce-panic", 1, panic_before_future);
    let result = MapReduce::new(mapper)
        .run([1], 0, |sum, value| Ok::<_, String>(sum + value))
        .await;
    assert!(matches!(
        result,
        Err(MapReduceError::MapperPanic {
            partition: 0,
            completed: 0
        })
    ));

    let mapper = Mapper::__new(41_500, "map-reduce-panic", 1, increment);
    let result = MapReduce::new(mapper)
        .run([1, 2], 0, |sum, value| Ok::<_, String>(sum + value))
        .await
        .unwrap();
    assert_eq!(result, 5);
    running.shutdown().await.unwrap();
}
