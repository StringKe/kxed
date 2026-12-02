use super::{call, client, echo_payload, push_varint, start, value_str};
use bytes::Bytes;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn auth_and_grants_precede_protobuf_decode_while_malformed_frames_stay_invalid() {
    let running = start().await;
    let mut g = client(&running).await;
    let bad = Bytes::from_static(&[0x0a, 0x05, b'a']);
    let sec = "/kxed.rpc.Kxed/GrpcItSecret";
    let echo_p = "/kxed.rpc.Kxed/GrpcItEcho";
    let user_auth = [("authorization", "Bearer ok")];
    let admin_auth = [("authorization", "Bearer admin")];
    let bad_auth = [("authorization", "Bearer bad")];
    for (p, body, hdrs, expected) in [
        (sec, bad.clone(), &[][..], tonic::Code::Unauthenticated),
        (sec, Bytes::new(), &[][..], tonic::Code::Unauthenticated),
        (
            sec,
            bad.clone(),
            &bad_auth[..],
            tonic::Code::Unauthenticated,
        ),
        (
            sec,
            echo_payload("hi"),
            &user_auth[..],
            tonic::Code::PermissionDenied,
        ),
        (
            sec,
            bad.clone(),
            &user_auth[..],
            tonic::Code::PermissionDenied,
        ),
        (
            sec,
            bad.clone(),
            &admin_auth[..],
            tonic::Code::InvalidArgument,
        ),
        (echo_p, bad, &[][..], tonic::Code::InvalidArgument),
    ] {
        let e = call(&mut g, p, body, hdrs).await.expect_err("err");
        assert_eq!(e.code(), expected, "{e}");
    }
    let ok = call(&mut g, sec, echo_payload("hi"), &admin_auth).await;
    assert_eq!(value_str(&ok.expect("admin")), "hi");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{}{sec}", running.http_addr());
    let resp = http
        .post(url)
        .header("content-type", "application/grpc")
        .body(vec![0u8, 1u8])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.headers().get("grpc-status").unwrap(), "3");
}

#[tokio::test(flavor = "multi_thread")]
async fn found_plus_input_merges_all_of_and_requires_explicit_id_presence() {
    let running = start().await;
    let mut g = client(&running).await;
    let p = "/kxed.rpc.Kxed/GrpcItRenameRecord";
    let auth = [("authorization", "Bearer ok")];
    let encode = |id: Option<u64>, title: &str| {
        let mut buf = Vec::new();
        if let Some(id) = id {
            push_varint(&mut buf, 1 << 3);
            push_varint(&mut buf, id);
        }
        if !title.is_empty() {
            push_varint(&mut buf, (2 << 3) | 2);
            push_varint(&mut buf, title.len() as u64);
            buf.extend_from_slice(title.as_bytes());
        }
        Bytes::from(buf)
    };
    let ok = call(&mut g, p, encode(Some(7), "renamed"), &auth)
        .await
        .unwrap();
    assert_eq!(value_str(&ok), "7:renamed");
    let zero_id = call(&mut g, p, encode(Some(0), "zero-id"), &auth)
        .await
        .unwrap();
    assert_eq!(value_str(&zero_id), "0:zero-id");
    let omitted = call(&mut g, p, encode(None, "no-id"), &auth)
        .await
        .expect_err("omitted id must not synthesize 0");
    assert_eq!(omitted.code(), tonic::Code::InvalidArgument, "{omitted}");
    let nf = call(&mut g, p, encode(Some(999), "x"), &auth)
        .await
        .expect_err("missing");
    assert_eq!(nf.code(), tonic::Code::NotFound, "{nf}");
    let inv = call(&mut g, p, encode(Some(7), ""), &auth)
        .await
        .expect_err("empty");
    assert_eq!(inv.code(), tonic::Code::InvalidArgument, "{inv}");
    assert_eq!(
        inv.metadata().get("kxed-error").unwrap(),
        "validation_failed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn proto3_zero_values_64bit_ints_and_option_presence_round_trip() {
    let running = start().await;
    let mut g = client(&running).await;
    let p = "/kxed.rpc.Kxed/GrpcItZero";
    // 缺席：required 保零值，#[serde(default)] limit=42，Option<T>/Option<Vec<T>> 为 None（proto3 repeated 无法区分缺席与 []）。
    let zero = call(&mut g, p, Bytes::new(), &[]).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&value_str(&zero)).unwrap();
    assert_eq!(v["active"], false);
    assert_eq!(v["big"], 0);
    assert_eq!(v["count"], 0);
    assert_eq!(v["limit"], 42);
    assert!(v["note"].is_null() && v["opt_num"].is_null() && v["opt_tags"].is_null());
    assert_eq!(v["tags"], json!([]));
    assert_eq!(v["text"], "");
    // 显式零与 64 位整数：limit=0 不触发 default=42，note=Some("")，opt_num=Some(0)，opt_tags=Some(["x"])。
    let mut exp = Vec::new();
    for n in [
        2 << 3,
        9_007_199_254_740_993_u64,
        4 << 3,
        0,
        (5 << 3) | 2,
        0,
        6 << 3,
        0,
        (7 << 3) | 2,
        1,
    ] {
        push_varint(&mut exp, n);
    }
    exp.push(b'x');
    let reply = call(&mut g, p, Bytes::from(exp), &[]).await.unwrap();
    let v: serde_json::Value = serde_json::from_str(&value_str(&reply)).unwrap();
    assert_eq!(v["big"], 9_007_199_254_740_993_i64);
    assert_eq!(v["limit"], 0);
    assert_eq!(v["note"], "");
    assert_eq!(v["opt_num"], 0);
    assert_eq!(v["opt_tags"], json!(["x"]));
}
