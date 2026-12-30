use super::Result;
use rustra::{
    events::{Event, Retry},
    i18n::{Catalog, Language},
    mail::Sink,
    notification::{Delivery, Notice},
    outbox::{Outcome, Store},
    postgres::{DataError, Database},
};
use std::{env, time::Duration};

pub async fn check(db: &Database) -> Result {
    let retry = Retry::new(2, Duration::from_millis(50), Duration::from_secs(1))?;
    let queue = Store::new(db.clone(), "notifications", retry, 5)?;
    queue.install().await?;
    let mut catalog = Catalog::default();
    catalog.insert(Language::English, "subject", "Welcome");
    catalog.insert(Language::Persian, "subject", "خوش آمدید");
    catalog.insert(Language::English, "text", "Your report is ready.");
    let mut delivery = Delivery {
        sink: Sink::local(
            env::var("RUSTRA_MAIL_PORT")?.parse()?,
            "sender@example.test",
        )?,
        catalog,
    };
    let notice = Notice {
        to: "reader@example.test".into(),
        locale: "fa-IR".into(),
        subject_key: "subject".into(),
        body_key: "text".into(),
    };
    let failed: Result<(), DataError> = db
        .transaction(Default::default(), async |tx| {
            notice.enqueue(&queue, tx, "rollback").await?;
            Err(DataError::Constraint)
        })
        .await;
    assert_eq!(failed, Err(DataError::Constraint));
    assert_eq!(queue.pending().await?, 0);
    let foreign = Event::new("other", 1, "other", &"invalid")?;
    db.transaction(Default::default(), async |tx| {
        queue.enqueue(tx, &foreign).await
    })
    .await?;
    assert_eq!(queue.publish_one(&mut delivery).await?, Outcome::Dead);
    db.transaction(Default::default(), async |tx| {
        notice.enqueue(&queue, tx, "welcome").await
    })
    .await?;
    assert_eq!(queue.pending().await?, 1);
    assert_eq!(queue.publish_one(&mut delivery).await?, Outcome::Sent);
    assert_eq!(queue.publish_one(&mut delivery).await?, Outcome::Idle);
    println!("outbox rollback, rejected schema, localized SMTP and idle poll passed");
    Ok(())
}
