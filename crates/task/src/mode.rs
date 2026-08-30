#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TaskMode {
    Normal,
    Map,
    MapReduce,
}
