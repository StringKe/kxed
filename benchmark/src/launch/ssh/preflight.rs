//! 拉起实例之前对每台主机的检查：目录存在、硬件画像一致，以及首次启动某个 binary 时与控制器的构建一致。
//! 画像不一致的主机让 N=10 倍率与绝对吞吐失去可比性；构建不一致时远端跑的不是被测的那次提交。

use super::{quote, text, SshConfig, Target};
use crate::baseline::HostProfile;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::net::UdpSocket;
use std::path::Path;
use std::sync::Arc;

/// EC2 的 DMI product_name 是实例类型；没有 DMI 时退到 IMDSv2，都取不到写 unknown。
const PRODUCT: &str = "{ cat /sys/devices/virtual/dmi/id/product_name 2>/dev/null || { t=$(curl -sf -m 2 -X PUT http://169.254.169.254/latest/api/token -H 'X-aws-ec2-metadata-token-ttl-seconds: 60') && curl -sf -m 2 -H \"X-aws-ec2-metadata-token: $t\" http://169.254.169.254/latest/meta-data/instance-type && echo; } || echo unknown; }";

/// 残留清理按 binary 目录杀进程，控制器从该目录运行在某台目标机上时会先杀掉自己。
pub(super) fn check_controller(targets: &[Arc<Target>], binary_dir: &Path) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    if !current.starts_with(binary_dir) {
        return Ok(());
    }
    match targets
        .iter()
        .find(|target| UdpSocket::bind((target.host, 0)).is_ok())
    {
        Some(target) => Err(format!(
            "controller {} runs on target {} from KXED_BENCH_SSH_BINARY_DIR; start it from another directory",
            current.display(),
            target.host
        )),
        None => Ok(()),
    }
}

/// 每台机器一次 ssh：确认可登录、目录存在并读出画像，避免把配置错误拖成启动超时。
pub(super) fn probe_hosts(
    targets: &[Arc<Target>],
    binary_dir: &Path,
    shared_dir: Option<&Path>,
) -> Result<Vec<(String, HostProfile)>, String> {
    let mut check = format!("test -d {}", quote(&text(binary_dir)?));
    if let Some(shared) = shared_dir {
        check.push_str(&format!(" && test -d {}", quote(&text(shared)?)));
    }
    check.push_str(&format!(" && nproc && uname -m && {PRODUCT}"));
    let mut profiles = Vec::with_capacity(targets.len());
    for target in targets {
        let output = target.run(&check)?;
        if !output.status.success() {
            return Err(format!(
                "{} lacks {} or the shared directory: {}",
                target.destination,
                binary_dir.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let profile = parse_profile(&String::from_utf8_lossy(&output.stdout))
            .map_err(|error| format!("{}: {error}", target.destination))?;
        profiles.push((target.destination.clone(), profile));
    }
    Ok(profiles)
}

/// 前 `measured` 个实例位承载被测进程，必须同画像；之后的 late 实例位（如 `kxed-fabric-orchestrator` 的 O4/O4b 进程）
/// 不参与倍率与绝对吞吐，画像单独返回供运行配置报告。`None` 表示全部主机都是被测实例位。
pub(super) fn split_profiles(
    mut profiles: Vec<(String, HostProfile)>,
    measured: Option<usize>,
) -> Result<(HostProfile, Vec<(String, HostProfile)>), String> {
    let late = profiles.split_off(measured.unwrap_or(profiles.len()).min(profiles.len()));
    Ok((require_uniform(&profiles)?, late))
}

impl SshConfig {
    /// 每台主机上的每个 binary 只核对一次；远端文件缺失或摘要不同都拒绝启动。
    pub(super) fn verify_build(
        &self,
        target: &Arc<Target>,
        index: usize,
        program: &Path,
    ) -> Result<(), String> {
        let name = program
            .file_name()
            .ok_or_else(|| format!("program {} has no file name", program.display()))?;
        let key = (index, name.to_os_string());
        let mut verified = self
            .verified
            .lock()
            .map_err(|_| "build verification lock poisoned".to_string())?;
        if verified.contains(&key) {
            return Ok(());
        }
        let local = local_digest(program)?;
        let remote = text(&self.binary_dir.join(name))?;
        let output = target.run(&format!("sha256sum -- {}", quote(&remote)))?;
        compare_digest(
            &target.destination,
            &name.to_string_lossy(),
            output.status.success(),
            &String::from_utf8_lossy(&output.stdout),
            &String::from_utf8_lossy(&output.stderr),
            &local,
        )?;
        verified.insert(key);
        Ok(())
    }
}

/// 远端输出依次是 `nproc`、`uname -m` 与机型三行；ssh launcher 只支持 Linux 主机。
pub(super) fn parse_profile(output: &str) -> Result<HostProfile, String> {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let [cpus, arch, product] = lines.as_slice() else {
        return Err(format!(
            "expected nproc, uname -m and the instance type, got {output:?}"
        ));
    };
    let cpus = cpus
        .parse()
        .map_err(|_| format!("nproc printed {cpus:?}"))?;
    Ok(HostProfile {
        os: "linux".to_string(),
        arch: (*arch).to_string(),
        cpus,
        product: (*product).to_string(),
        launcher: "ssh".to_string(),
        workers: None,
    })
}

pub(super) fn require_uniform(profiles: &[(String, HostProfile)]) -> Result<HostProfile, String> {
    let Some((_, first)) = profiles.first() else {
        return Err("KXED_BENCH_SSH_HOSTS lists no host".to_string());
    };
    if profiles.iter().all(|(_, profile)| profile == first) {
        return Ok(first.clone());
    }
    let listed: Vec<String> = profiles
        .iter()
        .map(|(host, profile)| {
            format!(
                "{host} cpus={} arch={} product={}",
                profile.cpus, profile.arch, profile.product
            )
        })
        .collect();
    Err(format!(
        "ssh hosts must share one hardware profile so results stay comparable: {}",
        listed.join("; ")
    ))
}

pub(super) fn local_digest(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 16];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub(super) fn compare_digest(
    host: &str,
    name: &str,
    success: bool,
    stdout: &str,
    stderr: &str,
    local: &str,
) -> Result<(), String> {
    if !success {
        return Err(format!(
            "{host} cannot hash {name}: {}; copy the controller's binaries with benchmark/aws/run.sh push-bin",
            stderr.trim()
        ));
    }
    let remote = stdout.split_whitespace().next().unwrap_or_default();
    if remote.eq_ignore_ascii_case(local) {
        return Ok(());
    }
    Err(format!(
        "{host} runs a different build of {name} (sha256 {remote} vs controller {local}); copy the controller's binaries with benchmark/aws/run.sh push-bin"
    ))
}

#[cfg(test)]
mod tests {
    use super::{compare_digest, local_digest, parse_profile, require_uniform, split_profiles};

    #[test]
    fn a_profile_needs_cpus_arch_and_product() {
        let profile = parse_profile("1\naarch64\nc7gd.medium\n").unwrap();
        assert_eq!(
            (
                profile.cpus,
                profile.arch.as_str(),
                profile.product.as_str()
            ),
            (1, "aarch64", "c7gd.medium")
        );
        assert!(parse_profile("1\naarch64\n").is_err());
        assert!(parse_profile("one\naarch64\nc7gd.medium\n").is_err());
    }

    #[test]
    fn hosts_with_different_profiles_are_rejected_by_name() {
        let reference = parse_profile("1\naarch64\nc7gd.medium\n").unwrap();
        let larger = parse_profile("2\naarch64\nc7gd.large\n").unwrap();
        let same = vec![
            ("a".to_string(), reference.clone()),
            ("b".to_string(), reference.clone()),
        ];
        assert_eq!(require_uniform(&same).unwrap(), reference);
        let mixed = vec![
            ("10.0.0.1".to_string(), reference),
            ("10.0.0.2".to_string(), larger),
        ];
        let error = require_uniform(&mixed).unwrap_err();
        assert!(error.contains("10.0.0.2 cpus=2"), "{error}");
    }

    #[test]
    fn only_measured_slots_must_share_a_profile_and_late_slots_are_reported() {
        let reference = parse_profile("1\naarch64\nc7gd.medium\n").unwrap();
        let controller = parse_profile("8\naarch64\nc7gd.2xlarge\n").unwrap();
        let hosts = |late: &crate::baseline::HostProfile| {
            vec![
                ("10.0.0.1".to_string(), reference.clone()),
                ("10.0.0.2".to_string(), reference.clone()),
                ("10.0.0.10".to_string(), late.clone()),
            ]
        };
        let (measured, late) = split_profiles(hosts(&controller), Some(2)).unwrap();
        assert_eq!(measured, reference);
        assert_eq!(late, vec![("10.0.0.10".to_string(), controller.clone())]);
        let (_, none_late) = split_profiles(hosts(&reference), Some(3)).unwrap();
        assert!(none_late.is_empty());
        let error = split_profiles(hosts(&controller), None).unwrap_err();
        assert!(error.contains("10.0.0.10 cpus=8"), "{error}");
        let error = split_profiles(hosts(&controller), Some(3)).unwrap_err();
        assert!(error.contains("10.0.0.10 cpus=8"), "{error}");
    }

    #[test]
    fn remote_digests_must_match_the_controller_build() {
        let local = "a".repeat(64);
        let listing = format!("{local}  /opt/kxed/kxed-fabric-node\n");
        assert!(compare_digest("h", "kxed-fabric-node", true, &listing, "", &local).is_ok());
        let other = format!("{}  /opt/kxed/kxed-fabric-node\n", "b".repeat(64));
        assert!(
            compare_digest("h", "kxed-fabric-node", true, &other, "", &local)
                .unwrap_err()
                .contains("different build")
        );
        assert!(
            compare_digest("h", "kxed-fabric-node", false, "", "No such file", &local)
                .unwrap_err()
                .contains("cannot hash")
        );
    }

    #[test]
    fn the_local_digest_is_the_file_sha256() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"abc").unwrap();
        assert_eq!(
            local_digest(file.path()).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
