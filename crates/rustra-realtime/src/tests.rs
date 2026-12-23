use super::*;
use rustra_security::authorization::Identity;

fn user(room: &str, writer: bool) -> Caller {
    Caller {
        identity: Identity {
            subject: "sam".into(),
            tenant: Some(room.into()),
            roles: if writer {
                ["writer".into()].into()
            } else {
                Default::default()
            },
            scopes: ["records".into()].into(),
            expires_at: 4_000_000_000,
        },
        trace_id: "test".into(),
    }
}

#[tokio::test]
async fn replay_is_bounded_and_live_join_is_gapless() {
    let service = Rooms::new(["a"]).unwrap();
    let writer = user("a", true);
    let first = service.publish(&writer, "a", "first").unwrap();
    for _ in 0..HISTORY {
        service.publish(&writer, "a", "more").unwrap();
    }
    let mut sub = service.subscribe(&writer, "a", Some(&first.id)).unwrap();
    let last = service.publish(&writer, "a", "last").unwrap();
    assert!(matches!(
        service.subscribe(&writer, "a", Some(&first.id)),
        Err(Error::Expired)
    ));
    for _ in 0..HISTORY {
        assert_eq!(sub.next().await.unwrap().text, "more");
    }
    assert_eq!(sub.next().await.unwrap().id, last.id);
    drop(sub);
    assert_eq!(service.active(), 0);
    assert!(matches!(
        Rooms::new(["a"])
            .unwrap()
            .subscribe(&writer, "a", Some(&last.id)),
        Err(Error::Expired)
    ));
    let mut expired = writer.clone();
    expired.identity.expires_at = 0;
    assert_eq!(
        service.history(&expired, "a").unwrap_err(),
        Error::Unauthenticated
    );
    assert!(service.publish(&writer, "a", " ").is_err());
    assert!(
        service
            .publish(&writer, "a", &"x".repeat(MAX_TEXT + 1))
            .is_err()
    );
    assert!(Rooms::new(["a", "a"]).is_err());
}

#[test]
fn subscriber_cap_is_per_room_and_shutdown_is_terminal() {
    let service = Rooms::new(["a", "b"]).unwrap();
    let alice = user("a", true);
    let bob = user("b", true);
    let mut group = (0..MAX_SUBSCRIBERS)
        .map(|_| service.subscribe(&alice, "a", None).unwrap())
        .collect::<Vec<_>>();
    assert!(matches!(
        service.subscribe(&alice, "a", None),
        Err(Error::Full)
    ));
    let other = service.subscribe(&bob, "b", None).unwrap();
    assert_eq!(service.active(), MAX_SUBSCRIBERS + 1);
    group.pop();
    let replacement = service.subscribe(&alice, "a", None).unwrap();
    drop((group, other, replacement));
    assert_eq!(service.active(), 0);
    service.shutdown();
    service.shutdown();
    assert!(matches!(
        service.subscribe(&alice, "a", None),
        Err(Error::Closed)
    ));
    assert_eq!(
        service.publish(&alice, "a", "late").unwrap_err(),
        Error::Closed
    );
}

#[tokio::test]
async fn overflow_removes_only_the_slow_consumer() {
    let service = Rooms::new(["a", "b"]).unwrap();
    let writer = user("a", true);
    let mut slow = service.subscribe(&writer, "a", None).unwrap();
    let mut fast = service.subscribe(&writer, "a", None).unwrap();
    for _ in 0..=QUEUE {
        let event = service.publish(&writer, "a", "hello").unwrap();
        assert_eq!(fast.next().await.unwrap().id, event.id);
    }
    assert_eq!(service.active(), 1);
    assert_eq!(slow.next().await.unwrap_err(), Error::Lagged);
    assert!(matches!(
        service.subscribe(&writer, "b", None),
        Err(Error::Forbidden)
    ));
    assert_eq!(
        service.publish(&user("a", false), "a", "bad").unwrap_err(),
        Error::Forbidden
    );
    service.shutdown();
    assert_eq!(fast.next().await.unwrap_err(), Error::Closed);
    assert_eq!(service.active(), 0);
}
