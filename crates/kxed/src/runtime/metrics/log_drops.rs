use crate::logging::LogDropCounter;

pub(crate) const NAME: &str = "kxed_log_dropped_lines_total";

/// 只在 `kxed::logging` 安装了 writer 时导出：应用自装 subscriber 时框架看不到丢行，写 0 会被当成日志完整。
pub(crate) fn render(output: &mut String, counter: Option<&LogDropCounter>) {
    if let Some(counter) = counter {
        super::write_scalar(
            output,
            NAME,
            "counter",
            "Log lines dropped because the non-blocking stdout writer installed by kxed::logging was full.",
            counter.dropped_lines(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::sync::mpsc;
    use tracing_appender::non_blocking::NonBlockingBuilder;

    /// 第一次 write 阻塞到测试放行，写入线程因此停在第一行，一行的缓冲必然装不下第三行。
    struct Stalled(Option<mpsc::Receiver<()>>);

    impl std::io::Write for Stalled {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if let Some(release) = self.0.take() {
                let _ = release.recv();
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn dropped_lines_of_a_full_writer_are_exported_and_absent_without_kxed_logging() {
        let mut output = String::new();
        render(&mut output, None);
        assert!(!output.contains(NAME), "{output}");

        let (release, stalled) = mpsc::channel();
        let (mut writer, worker) = NonBlockingBuilder::default()
            .lossy(true)
            .buffered_lines_limit(1)
            .finish(Stalled(Some(stalled)));
        let counter = LogDropCounter(writer.error_counter());
        for _ in 0..3 {
            writer.write_all(b"line\n").expect("lossy write");
        }
        let dropped = counter.dropped_lines();
        assert!(dropped >= 1, "dropped {dropped}");
        render(&mut output, Some(&counter));
        assert!(
            output.contains(&format!("# TYPE {NAME} counter\n{NAME} {dropped}\n")),
            "{output}"
        );
        release.send(()).expect("release the writer");
        drop(worker);
    }

    /// `run()` 默认安装的日志经同一个槽位进入 `/metrics`，应用不必自己接计数。
    #[tokio::test]
    async fn the_installed_counter_reaches_the_runtime_metrics() {
        let (writer, _worker) = NonBlockingBuilder::default()
            .lossy(true)
            .finish(std::io::sink());
        crate::logging::record_installed(LogDropCounter(writer.error_counter()));
        let config = kxed_fabric::FabricSettings::with_ephemeral_ports().expect("config");
        let window = std::time::Duration::from_secs(30);
        let runtime = crate::runtime::boot_runtime(config, 1, window, None)
            .await
            .expect("runtime");
        let output = runtime.render_metrics();
        assert!(output.contains(&format!("\n{NAME} 0\n")), "{output}");
        runtime.shutdown().await.expect("shutdown");
    }
}
