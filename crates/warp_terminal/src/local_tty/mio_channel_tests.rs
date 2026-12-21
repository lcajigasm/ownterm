use super::*;
use crate::SizeInfo;

fn resize(rows: usize) -> Message {
    Message::Resize(SizeInfo::new_without_font_metrics(rows, rows + 60))
}

fn expect_resize(receiver: &Receiver<Message>, rows: usize) {
    let (Message::Resize(size), None, None) = receiver.try_recv_reserved().unwrap() else {
        panic!("expected an uncharged resize");
    };
    assert_eq!(size, SizeInfo::new_without_font_metrics(rows, rows + 60));
}

#[test]
fn resize_bursts_coalesce_across_clones_and_reset_after_receive() {
    let (tx, rx) = channel();
    let other = tx.clone();
    for rows in 24..=1024 {
        let sender = if rows % 2 == 0 { &tx } else { &other };
        sender.send(resize(rows)).unwrap();
    }
    expect_resize(&rx, 1024);
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    other.send(resize(32)).unwrap();
    tx.send(resize(44)).unwrap();
    drop(tx);
    drop(other);
    let Message::Resize(size) = rx.try_recv().unwrap() else {
        panic!("missing final resize");
    };
    assert_eq!(size, SizeInfo::new_without_font_metrics(44, 104));
    assert!(matches!(
        rx.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn resize_does_not_cross_input_or_lifecycle_messages() {
    let (tx, rx) = channel();
    let other = tx.clone();
    for (rows, barrier) in [
        (24, Message::Input(Cow::Borrowed(b"x"))),
        (30, Message::ShutdownForReplacement),
        (36, Message::ChildExited),
        (42, Message::Shutdown),
    ] {
        tx.send(resize(rows)).unwrap();
        other.send(resize(rows + 1)).unwrap();
        other.send(barrier).unwrap();
    }
    tx.send(resize(48)).unwrap();

    expect_resize(&rx, 25);
    let (Message::Input(bytes), Some(_), None) = rx.try_recv_reserved().unwrap() else {
        panic!("missing charged input");
    };
    assert_eq!(&bytes[..], b"x");
    expect_resize(&rx, 31);
    assert!(matches!(rx.try_recv(), Ok(Message::ShutdownForReplacement)));
    expect_resize(&rx, 37);
    assert!(matches!(rx.try_recv(), Ok(Message::ChildExited)));
    expect_resize(&rx, 43);
    assert!(matches!(rx.try_recv(), Ok(Message::Shutdown)));
    expect_resize(&rx, 48);
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

#[test]
fn resize_after_receiver_drop_returns_unsent_message_even_with_pending_resize() {
    let (tx, rx) = channel();
    let other = tx.clone();
    tx.send(resize(24)).unwrap();
    drop(rx);
    let Err(TrySendError::Disconnected(Message::Resize(size))) = other.send(resize(36)) else {
        panic!("disconnected receiver must not accept a replacement resize");
    };
    assert_eq!(size, SizeInfo::new_without_font_metrics(36, 96));
}

#[test]
fn resize_at_input_limit_preserves_reserved_command_and_interrupt_order() {
    let (tx, rx) = channel();
    let permit = tx.reserve_input(INPUT_LIMIT - NODE_COST).unwrap();
    tx.send(resize(24)).unwrap();
    assert!(matches!(
        tx.send(Message::Input(Cow::Borrowed(b"x"))),
        Err(TrySendError::Full(_))
    ));
    tx.send(resize(30)).unwrap();
    tx.send_reserved(Cow::Borrowed(b"ab"), Some(1), permit)
        .unwrap();
    tx.send(resize(36)).unwrap();
    tx.send_agent_interrupt(Box::new(|| true)).unwrap();
    tx.send(resize(42)).unwrap();
    tx.send(resize(48)).unwrap();

    expect_resize(&rx, 30);
    let (Message::Input(bytes), Some(permit), Some(1)) = rx.try_recv_reserved().unwrap() else {
        panic!("missing reserved command or split");
    };
    assert_eq!(&bytes[..], b"ab");
    expect_resize(&rx, 36);
    let (Message::Input(bytes), Some(interrupt), None) = rx.try_recv_reserved().unwrap() else {
        panic!("missing reserved interrupt");
    };
    assert_eq!(&bytes[..], b"\x03");
    assert!(interrupt.interrupt_guard.is_some());
    expect_resize(&rx, 48);
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    drop((permit, interrupt));
    assert!(tx.reserve_input(INPUT_LIMIT - NODE_COST).is_some());
}

#[test]
fn resize_while_draining_delivers_last_size_before_each_key() {
    let (tx, rx) = channel();
    let writer = std::thread::spawn(move || {
        for key in 0..100u8 {
            for rows in 24..=1024 {
                tx.send(resize(rows)).unwrap();
            }
            tx.send(Message::Input(Cow::Owned(vec![key]))).unwrap();
        }
    });
    let mut last = 0;
    let mut expected = 0;
    loop {
        match rx.try_recv() {
            Ok(Message::Resize(size)) => {
                assert!(size.rows > last);
                last = size.rows;
            }
            Ok(Message::Input(bytes)) => {
                assert_eq!(last, 1024);
                assert_eq!(&bytes[..], [expected]);
                last = 0;
                expected += 1;
            }
            Err(mpsc::TryRecvError::Empty) => std::thread::yield_now(),
            Err(mpsc::TryRecvError::Disconnected) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    writer.join().unwrap();
    assert_eq!(expected, 100);
}
