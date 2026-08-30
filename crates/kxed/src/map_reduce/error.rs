use super::runtime::MAX_MAP_REDUCE_DEADLINE_LIMIT;
use crate::AppErr;

#[derive(Debug)]
pub enum MapReduceError<MapperError, ReducerError> {
    Overloaded,
    InvalidMaxInFlight {
        requested: usize,
        limit: usize,
    },
    InvalidDeadline,
    Unavailable {
        error: AppErr,
    },
    NoExecutionPlane,
    Mapper {
        partition: usize,
        completed: usize,
        error: MapperError,
    },
    Transport {
        partition: usize,
        completed: usize,
        error: AppErr,
    },
    MapperPanic {
        partition: usize,
        completed: usize,
    },
    Reducer {
        partition: usize,
        completed: usize,
        error: ReducerError,
    },
    ReducerPanic {
        partition: usize,
        completed: usize,
    },
    InputPanic {
        partition: usize,
        completed: usize,
    },
    Deadline {
        completed: usize,
    },
    Cancelled {
        completed: usize,
    },
}

impl<MapperError, ReducerError> MapReduceError<MapperError, ReducerError> {
    pub fn partition(&self) -> Option<usize> {
        match self {
            Self::Mapper { partition, .. }
            | Self::Transport { partition, .. }
            | Self::MapperPanic { partition, .. }
            | Self::Reducer { partition, .. }
            | Self::ReducerPanic { partition, .. }
            | Self::InputPanic { partition, .. } => Some(*partition),
            _ => None,
        }
    }

    pub fn completed(&self) -> usize {
        match self {
            Self::Mapper { completed, .. }
            | Self::Transport { completed, .. }
            | Self::MapperPanic { completed, .. }
            | Self::Reducer { completed, .. }
            | Self::ReducerPanic { completed, .. }
            | Self::InputPanic { completed, .. }
            | Self::Deadline { completed }
            | Self::Cancelled { completed } => *completed,
            Self::Overloaded
            | Self::InvalidMaxInFlight { .. }
            | Self::InvalidDeadline
            | Self::Unavailable { .. }
            | Self::NoExecutionPlane => 0,
        }
    }
}

impl<M: std::fmt::Display, R: std::fmt::Display> std::fmt::Display for MapReduceError<M, R> {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Overloaded => output.write_str("MapReduce operation capacity is full"),
            Self::InvalidMaxInFlight { requested, limit } => {
                write!(
                    output,
                    "MapReduce max_in_flight {requested} exceeds 1..={limit}"
                )
            }
            Self::InvalidDeadline => write!(
                output,
                "MapReduce deadline must satisfy 0 < deadline <= {MAX_MAP_REDUCE_DEADLINE_LIMIT:?}"
            ),
            Self::Unavailable { error } => write!(output, "MapReduce is unavailable: {error}"),
            Self::NoExecutionPlane => output.write_str("MapReduce has no Job execution plane"),
            Self::Mapper {
                partition, error, ..
            } => {
                write!(output, "MapReduce mapper {partition} failed: {error}")
            }
            Self::Transport {
                partition, error, ..
            } => {
                write!(
                    output,
                    "MapReduce partition {partition} transport failed: {error}"
                )
            }
            Self::MapperPanic { partition, .. } => {
                write!(output, "MapReduce mapper {partition} panicked")
            }
            Self::Reducer {
                partition, error, ..
            } => {
                write!(output, "MapReduce reducer {partition} failed: {error}")
            }
            Self::ReducerPanic { partition, .. } => {
                write!(output, "MapReduce reducer {partition} panicked")
            }
            Self::InputPanic { partition, .. } => {
                write!(output, "MapReduce input iterator panicked at {partition}")
            }
            Self::Deadline { .. } => output.write_str("MapReduce deadline elapsed"),
            Self::Cancelled { .. } => output.write_str("MapReduce was cancelled"),
        }
    }
}

impl<M, R> std::error::Error for MapReduceError<M, R>
where
    M: std::fmt::Debug + std::fmt::Display,
    R: std::fmt::Debug + std::fmt::Display,
{
}
