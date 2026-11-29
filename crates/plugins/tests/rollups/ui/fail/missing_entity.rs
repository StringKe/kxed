use kxed_plugins::rollups::RollupKey;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, RollupKey)]
struct MissingEntityKey {
    #[rollup(column = "Id")]
    id: i64,
}

fn main() {}
