use super::*;
use std::net::Ipv4Addr;

fn endpoint(last_octet: u8) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, last_octet), 1234)
}

fn timing() -> RetryTiming {
    RetryTiming {
        retry_delta: 30,
        max_retries: u32::MAX,
        timeout: 600,
    }
}

fn connections(config: LanConnectionConfig, peers: &[i32]) -> LanConnections {
    let mut result = LanConnections::new(config, timing());
    for &id in peers {
        result.add_peer(id, endpoint(id as u8)).unwrap();
    }
    result
}

fn frame(kind: u8, seq: u32, data: &[u8]) -> Vec<u8> {
    connection_frame(0xaa04, kind, seq, data)
}

#[test]
fn unreliable_bypasses_reliable_gap_without_ack_or_deduplication() {
    let mut receiver = connections(LanConnectionConfig::default(), &[1]);
    receiver
        .receive(endpoint(1), &frame(0, 1, b"later move"), &mut |_, _| {})
        .unwrap();
    for _ in 0..2 {
        receiver
            .receive(endpoint(1), &frame(1, 0, b"frame info"), &mut |_, _| {
                panic!("unreliable ACK")
            })
            .unwrap();
        assert_eq!(receiver.pop_received().unwrap().payload, b"frame info");
    }
    assert!(receiver.pop_received().is_none());
    receiver
        .receive(endpoint(1), &frame(0, 0, b"first move"), &mut |_, _| {})
        .unwrap();
    assert_eq!(receiver.pop_received().unwrap().payload, b"first move");
    assert_eq!(receiver.pop_received().unwrap().payload, b"later move");
}

#[test]
fn unreliable_is_sent_once_with_its_own_sequence_counter() {
    let mut sender = connections(LanConnectionConfig::default(), &[1]);
    sender.broadcast(b"move", Delivery::Reliable);
    sender.broadcast(b"frame", Delivery::Unreliable);
    sender.broadcast(b"next frame", Delivery::Unreliable);
    let mut sent = Vec::new();
    sender.service(31, &mut |_, data| sent.push(data.to_vec()));
    assert_eq!(
        sent.iter()
            .map(|data| (data[2], sequence(data)))
            .collect::<Vec<_>>(),
        [(0, 0), (1, 0), (1, 1)]
    );
    sent.clear();
    sender.service(62, &mut |_, data| sent.push(data.to_vec()));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0][2], 0);
}

#[test]
fn source_identity_and_bad_headers_cannot_reach_delivery() {
    let mut receiver = connections(LanConnectionConfig::default(), &[1]);
    let mut no_ack = |_, _: &[u8]| panic!("rejected input acknowledged");
    assert_eq!(
        receiver.receive(endpoint(2), &frame(0, 0, &[]), &mut no_ack),
        Err(ReceiveError::UnknownPeer(endpoint(2)))
    );
    assert_eq!(
        receiver.receive(endpoint(1), &[0; 13], &mut no_ack),
        Err(ReceiveError::ShortHeader)
    );
    let mut wrong_product = frame(0, 0, &[]);
    wrong_product[0] ^= 1;
    assert!(matches!(
        receiver.receive(endpoint(1), &wrong_product, &mut no_ack),
        Err(ReceiveError::WrongProduct { .. })
    ));
    assert_eq!(
        receiver.receive(endpoint(1), &frame(3, 0, &[]), &mut no_ack),
        Err(ReceiveError::UnknownKind(3))
    );
    assert_eq!(
        receiver.receive(endpoint(1), &frame(0, 0, &[0; 559]), &mut no_ack),
        Err(ReceiveError::PayloadTooLong)
    );
    assert!(receiver.pop_received().is_none());
}
