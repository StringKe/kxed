use super::WsClient;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const HANDSHAKE_WITHIN: Duration = Duration::from_secs(5);
const READ_BUDGET: Duration = Duration::from_millis(400);
const HEARTBEAT_EVERY: Duration = Duration::from_millis(20);
const DELAYED_FRAME: Duration = Duration::from_secs(1);
const IN_BUDGET_FRAME: Duration = Duration::from_millis(140);
const TRICKLE_STEP: Duration = Duration::from_millis(120);

fn server(
    run: impl FnOnce(WebSocket<TcpStream>, Receiver<()>) + Send + 'static,
) -> (WsClient, mpsc::Sender<()>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = mpsc::channel();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(HANDSHAKE_WITHIN)).unwrap();
        stream.set_write_timeout(Some(HANDSHAKE_WITHIN)).unwrap();
        run(tungstenite::accept(stream).unwrap(), stopped);
    });
    let client = WsClient::connect("127.0.0.1", port, "127.0.0.1", "/", HANDSHAKE_WITHIN).unwrap();
    (client, stop, server)
}

fn heartbeat_until(
    socket: &mut WebSocket<TcpStream>,
    stopped: &Receiver<()>,
    until: Instant,
) -> bool {
    while Instant::now() < until {
        if socket.send(Message::Ping(Vec::new().into())).is_err()
            || socket.send(Message::Pong(Vec::new().into())).is_err()
        {
            return false;
        }
        if stopped.recv_timeout(HEARTBEAT_EVERY).is_ok() {
            return false;
        }
    }
    true
}

#[test]
fn recv_rejects_data_after_total_budget_despite_heartbeats() {
    let (mut client, stop, server) = server(|mut socket, stopped| {
        if heartbeat_until(&mut socket, &stopped, Instant::now() + DELAYED_FRAME) {
            let _ = socket.send(Message::text("too late"));
        }
    });
    client.set_read_timeout(READ_BUDGET).unwrap();
    let result = client.recv();
    let _ = stop.send(());
    server.join().unwrap();
    assert!(
        result.is_err(),
        "continuous control frames extended recv past its total budget"
    );
}

#[test]
fn each_recv_gets_the_full_configured_budget() {
    let (mut client, stop, server) = server(|mut socket, stopped| {
        for text in ["first", "second", "third"] {
            if !heartbeat_until(&mut socket, &stopped, Instant::now() + IN_BUDGET_FRAME) {
                return;
            }
            if socket.send(Message::text(text)).is_err() {
                return;
            }
            loop {
                match socket.read() {
                    Ok(Message::Text(text)) if text == "next" => break,
                    Ok(_) => continue,
                    Err(_) => return,
                }
            }
        }
    });
    client.set_read_timeout(READ_BUDGET).unwrap();
    let result = (|| -> anyhow::Result<()> {
        for text in ["first", "second", "third"] {
            assert_eq!(client.recv()?.into_text()?, text);
            client.send_text("next")?;
        }
        Ok(())
    })();
    let _ = stop.send(());
    drop(client);
    server.join().unwrap();
    result.unwrap();
}

#[test]
fn recv_keeps_a_data_frame_that_completes_after_its_budget() {
    let (mut client, stop, server) = server(|mut socket, stopped| {
        let stream = socket.get_mut();
        stream.set_nodelay(true).unwrap();
        for byte in [0x81_u8, 0x02, b'o', b'k'] {
            if stream.write_all(&[byte]).is_err() || stream.flush().is_err() {
                return;
            }
            if stopped.recv_timeout(TRICKLE_STEP).is_ok() {
                return;
            }
        }
        let _ = stopped.recv_timeout(DELAYED_FRAME);
    });
    client.set_read_timeout(READ_BUDGET).unwrap();
    let result = client.recv();
    let _ = stop.send(());
    drop(client);
    server.join().unwrap();
    assert_eq!(result.unwrap().into_text().unwrap(), "ok");
}

#[test]
fn server_close_wait_has_a_total_budget_despite_heartbeats() {
    let (mut client, stop, server) = server(|mut socket, stopped| {
        if heartbeat_until(&mut socket, &stopped, Instant::now() + DELAYED_FRAME) {
            let _ = socket.close(None);
        }
    });
    client.set_read_timeout(READ_BUDGET).unwrap();
    let result = client.await_server_close();
    let _ = stop.send(());
    drop(client);
    server.join().unwrap();
    assert!(
        result.is_err(),
        "continuous control frames extended server close wait past its total budget"
    );
}

#[test]
fn await_end_rejects_close_after_total_budget_despite_heartbeats() {
    let (mut client, stop, server) = server(|mut socket, stopped| {
        if heartbeat_until(&mut socket, &stopped, Instant::now() + DELAYED_FRAME) {
            let _ = socket.close(None);
        }
    });
    let result = client.await_end(READ_BUDGET);
    let _ = stop.send(());
    drop(client);
    server.join().unwrap();
    assert!(
        result.is_err(),
        "continuous control frames extended await_end past its total budget"
    );
}

#[test]
fn close_reply_wait_uses_the_same_total_budget() {
    for await_end in [false, true] {
        let (mut client, stop, server) = server(|mut socket, stopped| {
            socket.close(None).unwrap();
            let _ = stopped.recv_timeout(DELAYED_FRAME);
        });
        client.set_read_timeout(READ_BUDGET).unwrap();
        let result = if await_end {
            client.await_end(READ_BUDGET)
        } else {
            client.await_server_close()
        };
        let _ = stop.send(());
        drop(client);
        server.join().unwrap();
        assert!(
            result.is_err(),
            "receiving Close did not bound the remaining handshake wait"
        );
    }
}

#[test]
fn await_end_does_not_change_the_next_recv_budget() {
    for end_budget in [HEARTBEAT_EVERY, HEARTBEAT_EVERY * 2, HEARTBEAT_EVERY * 3] {
        let (resume, waiting) = mpsc::channel();
        let (mut client, stop, server) = server(move |mut socket, stopped| {
            waiting.recv_timeout(HANDSHAKE_WITHIN).unwrap();
            if heartbeat_until(&mut socket, &stopped, Instant::now() + IN_BUDGET_FRAME) {
                let _ = socket.send(Message::text("still available"));
                let _ = stopped.recv_timeout(DELAYED_FRAME);
            }
        });
        client.set_read_timeout(READ_BUDGET).unwrap();
        assert!(client.await_end(end_budget).is_err());
        resume.send(()).unwrap();
        let result = client.recv();
        let acknowledged = stop.send(());
        drop(client);
        server.join().unwrap();
        acknowledged.expect("客户端读完数据前，服务端应保持连接");
        assert_eq!(result.unwrap().into_text().unwrap(), "still available");
    }
}
