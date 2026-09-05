use super::routing::RoutePool;
use super::runtime::{
    MapReduceRuntime, OperationOutcome, MAX_IN_FLIGHT_LIMIT, MAX_MAP_REDUCE_DEADLINE_LIMIT,
};
use super::{Cancellation, MapReduceError, Mapper};
use crate::{
    dispatch_error_from_reject, dispatch_remote_until_detailed, postcard_bytes, postcard_from,
    AppErr, DispatchRemoteError, DispatchReply, Runtime,
};
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

enum PartitionFailure<Error> {
    Business(Error),
    Transport(AppErr),
    Panic,
    Deadline,
}

type PartitionFuture<Output, Error> = Pin<
    Box<
        dyn Future<
                Output = (
                    usize,
                    kxed_fabric::NodeId,
                    Result<Output, PartitionFailure<Error>>,
                ),
            > + Send,
    >,
>;

pub(super) async fn run<Input, Output, Error, Inputs, Accumulator, Reducer, ReducerError>(
    mapper: Mapper<Input, Output, Error>,
    inputs: Inputs,
    initial: Accumulator,
    mut reducer: Reducer,
    deadline: Option<Duration>,
    max_in_flight: Option<usize>,
    cancellation: Arc<Cancellation>,
) -> Result<Accumulator, MapReduceError<Error, ReducerError>>
where
    Input: Serialize + DeserializeOwned + Send + 'static,
    Output: Serialize + DeserializeOwned + Send + 'static,
    Error: Serialize + DeserializeOwned + Send + 'static,
    Inputs: IntoIterator<Item = Input> + Send + 'static,
    Inputs::IntoIter: Send + 'static,
    Accumulator: Send + 'static,
    Reducer: FnMut(Accumulator, Output) -> Result<Accumulator, ReducerError> + Send + 'static,
    ReducerError: Send + 'static,
{
    validate_overrides(deadline, max_in_flight)?;
    let runtime = Runtime::current().map_err(|reject| MapReduceError::Unavailable {
        error: dispatch_error_from_reject(reject),
    })?;
    let route_snapshot = runtime.fabric.eligible_task_load_snapshot();
    let mut routes = RoutePool::new(&route_snapshot);
    if routes.is_empty() {
        return Err(MapReduceError::NoExecutionPlane);
    }
    let metrics = runtime.map_reduce.clone();
    let defaults = metrics.defaults();
    let deadline = deadline.unwrap_or(defaults.0);
    let max_in_flight = max_in_flight.unwrap_or(defaults.1);
    let Some(deadline) = Instant::now().checked_add(deadline) else {
        return Err(MapReduceError::InvalidDeadline);
    };
    let Some(mut operation) = metrics.begin() else {
        return Err(MapReduceError::Overloaded);
    };
    let mut inputs = match catch_unwind(AssertUnwindSafe(|| inputs.into_iter())) {
        Ok(inputs) => inputs,
        Err(_) => {
            operation.finish(OperationOutcome::Input);
            return Err(MapReduceError::InputPanic {
                partition: 0,
                completed: 0,
            });
        }
    };
    let timeout = tokio::time::sleep_until(deadline);
    tokio::pin!(timeout);
    let mut shutdown = runtime.shutdown_tx.subscribe();
    let mut pending = FuturesUnordered::<PartitionFuture<Output, Error>>::new();
    let mut buffered = BTreeMap::new();
    let mut accumulator = Some(initial);
    let mut exhausted = false;
    let mut next_partition = 0_usize;
    let mut next_reduce = 0_usize;
    let mut completed = 0_usize;

    loop {
        while !exhausted && pending.len() + buffered.len() < max_in_flight {
            let input = match catch_unwind(AssertUnwindSafe(|| inputs.next())) {
                Ok(Some(input)) => input,
                Ok(None) => {
                    exhausted = true;
                    break;
                }
                Err(_) => {
                    operation.finish(OperationOutcome::Input);
                    return Err(MapReduceError::InputPanic {
                        partition: next_partition,
                        completed,
                    });
                }
            };
            let Some(route) = routes.select() else {
                operation.finish(OperationOutcome::Transport);
                return Err(MapReduceError::NoExecutionPlane);
            };
            pending.push(partition(
                mapper,
                input,
                next_partition,
                route,
                crate::DispatchRoute {
                    runtime: runtime.clone(),
                    target: route,
                },
                deadline,
                metrics.clone(),
            ));
            next_partition = next_partition.saturating_add(1);
        }
        if exhausted && pending.is_empty() {
            operation.finish(OperationOutcome::Success);
            return Ok(accumulator.expect("accumulator is present"));
        }

        let finished = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                operation.finish(OperationOutcome::Cancelled);
                return Err(MapReduceError::Cancelled { completed });
            }
            _ = crate::wait_for_watch(&mut shutdown) => {
                operation.finish(OperationOutcome::Cancelled);
                return Err(MapReduceError::Cancelled { completed });
            }
            _ = &mut timeout => {
                operation.finish(OperationOutcome::Deadline);
                return Err(MapReduceError::Deadline { completed });
            }
            value = pending.next(), if !pending.is_empty() => value,
        };
        let Some((partition, route, result)) = finished else {
            continue;
        };
        routes.release(route);
        match result {
            Ok(output) => {
                buffered.insert(partition, output);
            }
            Err(PartitionFailure::Business(error)) => {
                operation.finish(OperationOutcome::Mapper);
                return Err(MapReduceError::Mapper {
                    partition,
                    completed,
                    error,
                });
            }
            Err(PartitionFailure::Transport(error)) => {
                operation.finish(OperationOutcome::Transport);
                return Err(MapReduceError::Transport {
                    partition,
                    completed,
                    error,
                });
            }
            Err(PartitionFailure::Panic) => {
                operation.finish(OperationOutcome::Panic);
                return Err(MapReduceError::MapperPanic {
                    partition,
                    completed,
                });
            }
            Err(PartitionFailure::Deadline) => {
                operation.finish(OperationOutcome::Deadline);
                return Err(MapReduceError::Deadline { completed });
            }
        }

        while let Some(output) = buffered.remove(&next_reduce) {
            let current = accumulator.take().expect("accumulator is present");
            match catch_unwind(AssertUnwindSafe(|| reducer(current, output))) {
                Ok(Ok(next)) => accumulator = Some(next),
                Ok(Err(error)) => {
                    operation.finish(OperationOutcome::Reducer);
                    return Err(MapReduceError::Reducer {
                        partition: next_reduce,
                        completed,
                        error,
                    });
                }
                Err(_) => {
                    operation.finish(OperationOutcome::Panic);
                    return Err(MapReduceError::ReducerPanic {
                        partition: next_reduce,
                        completed,
                    });
                }
            }
            next_reduce = next_reduce.saturating_add(1);
            completed = next_reduce;
        }
    }
}

fn validate_overrides<MapperError, ReducerError>(
    deadline: Option<Duration>,
    max_in_flight: Option<usize>,
) -> Result<(), MapReduceError<MapperError, ReducerError>> {
    if deadline.is_some_and(|value| value.is_zero() || value > MAX_MAP_REDUCE_DEADLINE_LIMIT) {
        return Err(MapReduceError::InvalidDeadline);
    }
    if max_in_flight.is_some_and(|value| value == 0 || value > MAX_IN_FLIGHT_LIMIT) {
        return Err(MapReduceError::InvalidMaxInFlight {
            requested: max_in_flight.expect("invalid override is present"),
            limit: MAX_IN_FLIGHT_LIMIT,
        });
    }
    Ok(())
}

fn partition<Input, Output, Error>(
    mapper: Mapper<Input, Output, Error>,
    input: Input,
    partition: usize,
    node: kxed_fabric::NodeId,
    route: crate::DispatchRoute,
    deadline: Instant,
    metrics: Arc<MapReduceRuntime>,
) -> PartitionFuture<Output, Error>
where
    Input: Serialize + Send + 'static,
    Output: DeserializeOwned + Send + 'static,
    Error: DeserializeOwned + Send + 'static,
{
    Box::pin(async move {
        let local = route.is_local();
        let mut guard = metrics.partition(local).await;
        let result = execute(mapper, input, route, deadline).await;
        if result.is_ok() {
            guard.success();
        } else {
            guard.failure();
        }
        (partition, node, result)
    })
}

async fn execute<Input, Output, Error>(
    mapper: Mapper<Input, Output, Error>,
    input: Input,
    route: crate::DispatchRoute,
    deadline: Instant,
) -> Result<Output, PartitionFailure<Error>>
where
    Input: Serialize + Send + 'static,
    Output: DeserializeOwned + Send + 'static,
    Error: DeserializeOwned + Send + 'static,
{
    if route.is_local() {
        return AssertUnwindSafe(async { (mapper.local)(input).await })
            .catch_unwind()
            .await
            .map_err(|_| PartitionFailure::Panic)?
            .map_err(PartitionFailure::Business);
    }
    let payload = postcard_bytes(&input)
        .and_then(|args| crate::dispatch_request_bytes(mapper.identity, mapper.version, args))
        .map_err(dispatch_error_from_reject)
        .map_err(PartitionFailure::Transport)?;
    let reply = match dispatch_remote_until_detailed(route, mapper.kind, payload, deadline).await {
        Ok(reply) => reply,
        Err(DispatchRemoteError::HandlerPanic) => return Err(PartitionFailure::Panic),
        Err(DispatchRemoteError::Timeout) => return Err(PartitionFailure::Deadline),
        Err(DispatchRemoteError::App(error)) => return Err(PartitionFailure::Transport(error)),
    };
    match postcard_from::<DispatchReply<Output, Error>>(&reply) {
        Some(DispatchReply::Ok(output)) => Ok(output),
        Some(DispatchReply::BusinessErr(error)) => Err(PartitionFailure::Business(error)),
        None => Err(PartitionFailure::Transport(AppErr::message(
            "MapReduce dispatch decode",
        ))),
    }
}
