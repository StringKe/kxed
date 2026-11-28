use crate::task::durable::envelope::MAX_ENVELOPE_OVERHEAD;
use crate::task::registry::ChildSpec;
use crate::task::{TaskSettings, MAX_TASK_KEY_BYTES};

pub(crate) fn reservation(
    input_limit: usize,
    result_limit: usize,
    child: &ChildSpec,
    children: usize,
) -> Option<usize> {
    children
        .checked_mul(MAX_TASK_KEY_BYTES + std::mem::size_of::<crate::task::ChildKey>() * 2)?
        .checked_add(input_limit.checked_mul(2)?)?
        .checked_add(MAX_ENVELOPE_OVERHEAD.checked_mul(2)?)?
        .checked_add(child.input_limit)?
        .checked_add(child.result_limit)?
        .checked_add(result_limit)
}

pub(crate) fn accepts(
    settings: &TaskSettings,
    input_limit: usize,
    result_limit: usize,
    child: &ChildSpec,
) -> bool {
    child.result_limit <= settings.result_bytes
        && reservation(
            input_limit,
            result_limit,
            child,
            settings.map_per_root_children,
        )
        .is_some_and(|bytes| bytes <= settings.map_total_bytes)
}
