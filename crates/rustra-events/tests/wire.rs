use rustra_events::{Event, Retry};
use std::time::Duration;

#[test]
fn rejects_bad_envelopes_and_preserves_identity() {
    let event = Event::new("order.created", 1, "request-1", &42).unwrap();
    let wire = event.encode().unwrap();
    assert_eq!(Event::decode(&wire).unwrap(), event);
    assert_eq!(event.read::<i64>("order.created", 1).unwrap(), 42);
    assert!(event.read::<i64>("order.created", 2).is_err());
    assert!(Event::new("order.created", 0, "request-1", &42).is_err());
    assert!(Event::new("bad name", 1, "request-1", &42).is_err());
    assert!(Event::new("ok", 1, "bad\nvalue", &42).is_err());
    assert!(Event::decode(b"{").is_err());
    assert!(Event::new("ok", 1, "req", &"x".repeat(262145)).is_err());
    let mut broken: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    broken["traceparent"] = serde_json::json!("untrusted");
    assert!(Event::decode(&serde_json::to_vec(&broken).unwrap()).is_err());
}

#[test]
fn bounded_retry_policy() {
    let base = Duration::from_millis(100);
    assert!(Retry::new(0, base, base).is_err());
    assert!(Retry::new(2, Duration::ZERO, base).is_err());
    let policy = Retry::new(3, base, base * 2).unwrap();
    for _ in 0..50 {
        assert!((base / 2..=base).contains(&policy.delay(1)));
        assert!((base..=base * 2).contains(&policy.delay(2)));
        assert!((base..=base * 2).contains(&policy.delay(999)));
    }
}
