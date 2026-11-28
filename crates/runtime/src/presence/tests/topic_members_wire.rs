use super::topic_members::{bind, uid, Rooms};
use super::*;
use crate::presence::members::{decode_query, decode_reply, encode_query, encode_reply};

fn members_ask(payload: Bytes) -> Envelope {
    Envelope {
        id: 1,
        corr: 0,
        kind: TOPIC_MEMBERS_KIND,
        dest: Dest::Local,
        payload,
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    }
}

#[tokio::test]
async fn presence_handler_answers_member_asks_only_with_a_source() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let rooms = Arc::new(Rooms::default());
    let frank = uid("frank");
    let _frank = bind(&presence, &frank);
    rooms.join("lobby", &frank);
    let query = encode_query("lobby", 5);

    let serving =
        PresenceHandler::wrap_with_topic_members(presence.clone(), CountingHandler::new(), rooms);
    serving
        .admit(InboundMode::RemoteAsk, &members_ask(query.clone()))
        .expect("an ask is admitted");
    let reply = serving
        .on_ask(members_ask(query.clone()))
        .await
        .expect("reply");
    assert_eq!(decode_reply(&reply, 5).expect("reply").uids, vec![frank]);

    let silent = PresenceHandler::wrap(presence.clone(), CountingHandler::new());
    let refused = silent.admit(InboundMode::RemoteAsk, &members_ask(query.clone()));
    assert_eq!(refused, Err(Reject::NoRoute));
    assert!(silent.on_ask(members_ask(query)).await.is_err());
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[test]
fn replies_stay_within_one_fabric_frame_and_round_trip() {
    let query = encode_query("lobby", 7);
    let decoded = decode_query(&query).expect("query");
    assert_eq!((decoded.topic.as_str(), decoded.limit), ("lobby", 7));
    let mut trailing = query.to_vec();
    trailing.push(0);
    assert!(decode_query(&trailing).is_none());

    let large: Vec<Uid> = (0..4u8)
        .map(|index| Uid(Bytes::from(vec![index; MAX_PAYLOAD / 3])))
        .collect();
    let reply = encode_reply(large, false);
    assert!(reply.len() <= MAX_PAYLOAD, "{}", reply.len());
    let decoded = decode_reply(&reply, MAX_TOPIC_MEMBERS).expect("reply");
    assert_eq!(decoded.uids.len(), 2);
    assert!(decoded.truncated);

    let small = encode_reply(vec![uid("a"), uid("b")], false);
    assert!(
        decode_reply(&small, 1).is_none(),
        "a reply above the asked limit is rejected"
    );
}

#[test]
fn invalid_queries_convert_into_settled_400_responses_with_question_mark() {
    fn handler(topic: &str, limit: usize) -> Result<(), kxed_core::AppErr> {
        crate::presence::members::validate(topic, limit)?;
        Ok(())
    }
    for (topic, limit, code) in [
        ("", 1, "presence_invalid_topic"),
        ("lobby", 0, "presence_invalid_limit"),
        ("lobby", MAX_TOPIC_MEMBERS + 1, "presence_invalid_limit"),
    ] {
        let response = handler(topic, limit).expect_err("invalid query");
        assert_eq!(response.status(), kxed_core::StatusCode::BAD_REQUEST);
        assert_eq!(response.code(), Some(code));
        assert_eq!(
            kxed_core::CallFailure::class(&response),
            kxed_core::FailureClass::Settled
        );
        assert!(!kxed_core::CallFailure::may_have_executed(&response));
    }
    assert!(handler("lobby", MAX_TOPIC_MEMBERS).is_ok());
}
