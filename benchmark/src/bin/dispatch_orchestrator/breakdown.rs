//! `--local-breakdown`：N=1、1 线程的本机轻量调用分四种方式交替测量，按每次调用的 App CPU 拆出
//! postcard 往返与其余 dispatch 路径各自的份额，并用 `u64` 参数的 dispatch 对照结构体参数。

use super::measurement::{self, Sample};
use super::process::Node;
use super::protocol::Mode;
use kxed_bench::launch::{ports, Launcher};
use kxed_bench::selection::median;

const MODES: [Mode; 4] = [Mode::Tokio, Mode::Codec, Mode::Dispatch, Mode::NativeAdd];
const REPETITIONS: usize = 5;

pub async fn run(launcher: &Launcher, light: &[u64]) -> Result<(), String> {
    println!(
        "DISPATCH_CONFIG {}",
        kxed::serde_json::json!({
            "local_breakdown": true, "nodes": 1, "threads_per_app": 1, "light_calls": light.len(),
            "repetitions": REPETITIONS, "window": 64, "modes": MODES,
            "attribution": "per-call App CPU medians; codec = codec - tokio, rest of dispatch = dispatch - codec, struct arguments = dispatch - native_add",
            "launcher": launcher.kind(), "launcher_settings": launcher.settings(), "instances": launcher.instances(1)?,
        })
    );
    let reservation = launcher.reserve_udp(0, ports::GOSSIP)?;
    let addresses = vec![reservation.address.to_string()];
    drop(reservation);
    let namespace = format!("dispatch-breakdown-{}", uuid::Uuid::new_v4().simple());
    let mut nodes = vec![Node::spawn(launcher, &namespace, &addresses, 0, 1)?];
    let measured = measure(&mut nodes, light).await;
    let stopped = nodes[0].stop().await;
    measured.and(stopped)?;
    println!("DISPATCH PASS");
    Ok(())
}

async fn measure(nodes: &mut [Node], light: &[u64]) -> Result<(), String> {
    nodes[0].ready().await?;
    super::converge(nodes).await?;
    for mode in MODES {
        measurement::run(nodes, 1, mode, &light[..32], false, 0).await?;
    }
    let mut samples: [Vec<Sample>; MODES.len()] = Default::default();
    for repetition in 1..=REPETITIONS {
        for offset in 0..MODES.len() {
            let index = (offset + repetition - 1) % MODES.len();
            samples[index]
                .push(measurement::run(nodes, 1, MODES[index], light, false, repetition).await?);
        }
    }
    let calls = light.len() as f64;
    let cpu = samples.each_ref().map(|samples| {
        median(
            samples
                .iter()
                .map(|sample| sample.cpu_seconds * 1e6 / calls)
                .collect(),
        )
    });
    let rate = samples
        .each_ref()
        .map(|samples| median(samples.iter().map(|sample| sample.per_second).collect()));
    let [tokio, codec, dispatch, native_add] = cpu;
    println!(
        "DISPATCH_BREAKDOWN {}",
        kxed::serde_json::json!({
            "per_second": {"tokio": rate[0], "codec": rate[1], "dispatch": rate[2], "native_add": rate[3]},
            "cpu_us_per_call": {"tokio": tokio, "codec": codec, "dispatch": dispatch, "native_add": native_add},
            "attributed_us_per_call": {
                "postcard_round_trip": codec - tokio,
                "dispatch_without_codec": dispatch - codec,
                "struct_arguments": dispatch - native_add,
            },
        })
    );
    Ok(())
}
