use super::layout;
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 每个端口的发送队列上限：被暂停的 guest 停止消费，队列满了只丢它自己的帧，和交换机行为一致，不会拖住其他端口。
const QUEUE_FRAMES: usize = 4096;
const MAX_FRAME: usize = 1 << 16;

type Ports = Arc<Mutex<Vec<(u64, SyncSender<Arc<Vec<u8>>>)>>>;

/// 宿主没有 root 无法建 vmnet 或 tap，macOS 上的 qemu 组播也不在回环上互通，所以用一个用户态二层集线器：qemu 的 `stream` 网络后端按 4 字节大端长度分帧，集线器把每一帧泛洪给其余端口。
pub fn serve() -> Result<()> {
    let path = layout::hub_socket();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {}", path.display()))?;
    let ports: Ports = Arc::default();
    let mut next = 0_u64;
    for stream in listener.incoming() {
        let stream = stream?;
        next += 1;
        attach(next, stream, ports.clone())?;
    }
    Ok(())
}

fn attach(id: u64, stream: UnixStream, ports: Ports) -> Result<()> {
    let (sender, receiver) = sync_channel::<Arc<Vec<u8>>>(QUEUE_FRAMES);
    ports.lock().expect("ports").push((id, sender));
    let mut writer = stream.try_clone()?;
    std::thread::spawn(move || {
        for frame in receiver {
            if writer.write_all(&frame).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        let mut reader = stream;
        while let Ok(frame) = read_frame(&mut reader) {
            let frame = Arc::new(frame);
            for (other, sender) in ports.lock().expect("ports").iter() {
                if *other != id {
                    let _ = sender.try_send(frame.clone());
                }
            }
        }
        ports
            .lock()
            .expect("ports")
            .retain(|(other, _)| *other != id);
    });
    Ok(())
}

/// 返回带长度前缀的完整帧，转发时原样写出。
fn read_frame(reader: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut header = [0_u8; 4];
    reader.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if length > MAX_FRAME {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut frame = Vec::with_capacity(4 + length);
    frame.extend_from_slice(&header);
    frame.resize(4 + length, 0);
    reader.read_exact(&mut frame[4..])?;
    Ok(frame)
}

fn running() -> bool {
    UnixStream::connect(layout::hub_socket()).is_ok()
}

/// 以脱离终端的后台进程运行同一个 xtask 二进制的 `vm hub`，日志写进 `.local/vm/hub.log`。
pub fn start() -> Result<()> {
    if running() {
        return Ok(());
    }
    let log = std::fs::File::create(layout::directory().join("hub.log"))?;
    let child = Command::new(std::env::current_exe()?)
        .args(["vm", "hub"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .context("start the vm hub")?;
    std::fs::write(layout::directory().join("hub.pid"), child.id().to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !running() {
        if Instant::now() >= deadline {
            bail!("vm hub did not start; see .local/vm/hub.log");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub fn stop() -> Result<()> {
    let pid_file = layout::directory().join("hub.pid");
    if let Ok(text) = std::fs::read_to_string(&pid_file) {
        if let Ok(pid) = text.trim().parse::<u32>() {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
        std::fs::remove_file(&pid_file)?;
    }
    let _ = std::fs::remove_file(layout::hub_socket());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_keeps_its_length_prefix_and_oversized_frames_are_refused() {
        let mut wire: &[u8] = &[0, 0, 0, 3, 1, 2, 3, 9];
        assert_eq!(read_frame(&mut wire).unwrap(), vec![0, 0, 0, 3, 1, 2, 3]);
        let mut huge: &[u8] = &[0, 1, 0, 1];
        assert!(read_frame(&mut huge).is_err());
        let mut short: &[u8] = &[0, 0, 0, 5, 1];
        assert!(read_frame(&mut short).is_err());
    }
}
