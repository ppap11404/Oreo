use super::*;
fn timing() -> RetryTiming {
    // Original constructor48BE60, before caller540C60 selects session timing.
    RetryTiming {
        retry_delta: 2,
        max_retries: u32::MAX,
        timeout: 60,
    }
}

fn channel(send_capacity: usize, receive_capacity: usize) -> GlobalChannel {
    GlobalChannel::new(
        GlobalConfig {
            send_capacity,
            receive_capacity,
            ..Default::default()
        },
        timing(),
    )
}

#[test]
fn online_ack_requires_its_sent_destination_and_exposes_one_actual_response_sample() {
    let target = SocketAddrV4::new(Ipv4Addr::new(127, 77, 0, 30), 1234);
    let wrong = SocketAddrV4::new(Ipv4Addr::new(127, 77, 0, 2), 1234);
    let mut sender = channel(8, 8);
    sender.require_authenticated_acknowledgments();
    let sequence = sender.next_send_sequence();
    assert!(sender.send(
        &[],
        GlobalDestination::direct(target),
        Delivery::Reliable,
        0
    ));
    let ack = sender.frame(2, sequence, &[]);
    assert_eq!(
        sender.receive(target, 0, &ack, &mut |_, _| {}),
        Err(GlobalReceiveError::UnmatchedAcknowledgment),
        "unsent messages cannot measure RTT"
    );
    sender.service(100, &mut |_, _| {});
    assert_eq!(
        sender.receive(wrong, 0, &ack, &mut |_, _| {}),
        Err(GlobalReceiveError::UnmatchedAcknowledgment)
    );
    sender.receive(target, 0, &ack, &mut |_, _| {}).unwrap();
    sender.service(110, &mut |_, _| {});
    assert_eq!(
        sender.pop_response_time(),
        Some(GlobalResponseTime {
            destination: GlobalDestination::direct(target),
            sequence,
            elapsed: 10,
        })
    );
    assert!(sender.pop_response_time().is_none());
    assert_eq!(sender.queued_send_count(), 0);
    sender.reset();
    assert!(sender.send(
        &[],
        GlobalDestination::direct(target),
        Delivery::Reliable,
        0
    ));
    sender.service(120, &mut |_, _| {});
    assert_eq!(
        sender.receive(wrong, 0, &ack, &mut |_, _| {}),
        Err(GlobalReceiveError::UnmatchedAcknowledgment),
        "reset retains online source policy"
    );
}

#[test]
fn a_reliable_batch_is_delivered_once_every_recipient_acks_its_own_sequence() {
    let first = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 1234);
    let second = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 1234);
    let mut sender = channel(8, 8);
    assert!(sender.send(
        b"chat",
        GlobalDestination::direct(first),
        Delivery::Reliable,
        0
    ));
    let batch = sender
        .send_reliable_batch(b"release", &[first, second])
        .unwrap();
    sender.service(1000, &mut |_, _| {});
    // Sequence 0 is the earlier chat; the batch holds 1 and 2.
    for (source, sequence, delivered) in [(first, 0, false), (first, 1, false), (second, 2, true)] {
        let ack = sender.frame(2, sequence, &[]);
        sender.receive(source, 0, &ack, &mut |_, _| {}).unwrap();
        sender.service(1001, &mut |_, _| {});
        assert_eq!(
            sender.batch_delivered(batch),
            delivered,
            "after ACK {sequence}"
        );
    }
}
