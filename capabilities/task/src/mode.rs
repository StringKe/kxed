/// 后台任务的执行模式：单步任务、扇出 Map 子图或两阶段 MapReduce 子图。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TaskMode {
    Normal,
    Map,
    MapReduce,
}
