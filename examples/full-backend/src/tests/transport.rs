//! 业务 TCP 与 UDP 只把验过 JWT 的连接或来源 bind 到 uid，自报的名字只得到 echo。

use super::frame::{read_frame, write_frame};
use super::{message, run, token};
use kxed::testing::EVENT_LIMIT;
use kxed::tokio::time::{sleep, Instant};
use std::time::Duration;

#[test]
fn anonymous_tcp_clients_are_not_bound_and_do_not_receive_lobby_broadcasts() {
    run(|running| async move {
        let mut tcp = running.tcp("main").await.unwrap().into_stream();
        write_frame(&mut tcp, b"mallory").await;
        write_frame(&mut tcp, b"ready").await;
        assert_eq!(read_frame(&mut tcp).await, b"ready");
        let operator = running.client().with_token(token::operator());
        let body = message("operator only");
        operator
            .post_json("/push/tcp%3Amallory", &body)
            .await
            .assert_status(404);
        operator
            .post_json("/broadcast/lobby", &body)
            .await
            .assert_status(200);
        write_frame(&mut tcp, b"after").await;
        assert_eq!(read_frame(&mut tcp).await, b"after");
        running.shutdown().await.unwrap();
    });
}

/// 来源地址可以伪造：数据报自报的名字不 bind，带验过的 JWT 才把来源绑到 `udp:<subject>`。
#[test]
fn udp_binds_only_a_verified_token_subject() {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        let body = message("hi");
        let udp = running.udp("main").await.unwrap();
        udp.send(b"mallory").await.unwrap();
        assert_eq!(udp.recv().await.unwrap(), &b"mallory"[..]);
        operator
            .post_json("/push/udp%3Amallory", &body)
            .await
            .assert_status(404);

        let user = token::user("1001");
        udp.send(user.as_bytes()).await.unwrap();
        assert_eq!(udp.recv().await.unwrap(), user.as_bytes());
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            let pushed = operator.post_json("/push/udp%3A1001", &body).await;
            if pushed.status() == 200 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{}: {}",
                pushed.status(),
                pushed.text()
            );
            sleep(Duration::from_millis(50)).await;
        }
        running.shutdown().await.unwrap();
    });
}
