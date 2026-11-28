//! 数据目录的来源：C5b 写满用限容量 tmpfs，C5 慢盘用 docker 主机上可 `fsfreeze` 的目录。

/// 数据目录挂在限容量 tmpfs 上，写满后服务器侧写入返回 ENOSPC。`binlog` 只对 MySQL 有意义。
#[derive(Clone, Copy, Debug)]
pub struct DataVolume {
    pub size_mib: u32,
    pub binlog: bool,
}

#[derive(Clone, Debug)]
pub enum Mount {
    Tmpfs(DataVolume),
    /// docker 主机上的目录，由 `slow_disk` 的辅助容器挂成 loop ext4。
    Bind(String),
}

impl Mount {
    pub fn args(&self, dir: &str) -> [String; 2] {
        match self {
            Self::Tmpfs(volume) => [
                "--tmpfs".to_owned(),
                format!("{dir}:size={}m", volume.size_mib),
            ],
            Self::Bind(source) => ["-v".to_owned(), format!("{source}:{dir}")],
        }
    }

    /// 写满形态才需要的服务器设置：关 binlog、AOF 改 `everysec`；慢盘保持缺省持久化。
    pub fn fills(&self) -> Option<DataVolume> {
        match self {
            Self::Tmpfs(volume) => Some(*volume),
            Self::Bind(_) => None,
        }
    }
}
