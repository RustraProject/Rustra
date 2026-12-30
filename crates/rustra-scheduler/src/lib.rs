//! Transactional scheduling. Cron uses civil time, intervals use elapsed time.
use croner::Cron;
use jiff::{Timestamp, tz::TimeZone};
use rustra_events::{Event, valid_name};
use rustra_jobs::Queue;
use rustra_sqlx::{DataError, sqlx};
use std::time::Duration;

pub const SCHEMA: &str = include_str!("../schema.sql");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid schedule or time out of range")]
    Invalid,
    #[error("schedule name already bound to another specification")]
    Conflict,
    #[error(transparent)]
    Dispatch(#[from] rustra_jobs::Error),
    #[error(transparent)]
    Database(#[from] DataError),
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e.into())
    }
}

pub struct Schedule {
    spec: String,
    rule: Rule,
}
enum Rule {
    Every(i64),
    Calendar(Box<Cron>, TimeZone),
}

impl Schedule {
    pub fn every(period: Duration) -> Result<Self, Error> {
        let ms = i64::try_from(period.as_millis()).map_err(|_| Error::Invalid)?;
        if ms == 0 || !period.subsec_nanos().is_multiple_of(1_000_000) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            spec: format!("every {ms}"),
            rule: Rule::Every(ms),
        })
    }
    /// Fixed local times run at the first valid instant after a gap, and
    /// only once at the earlier instant of a fold. Wildcards follow Croner.
    pub fn cron(pattern: &str, zone: &str) -> Result<Self, Error> {
        if pattern.len() > 256 || zone.len() > 128 {
            return Err(Error::Invalid);
        }
        let tz = TimeZone::get(zone).map_err(|_| Error::Invalid)?;
        let cron = pattern.parse::<Cron>().map_err(|_| Error::Invalid)?;
        Ok(Self {
            spec: format!("cron {zone} {pattern}"),
            rule: Rule::Calendar(Box::new(cron), tz),
        })
    }
    pub fn next_after(&self, ms: i64) -> Result<i64, Error> {
        match &self.rule {
            Rule::Every(step) => ms.checked_add(*step).ok_or(Error::Invalid),
            Rule::Calendar(cron, zone) => {
                let t = Timestamp::from_millisecond(ms)
                    .map_err(|_| Error::Invalid)?
                    .to_zoned_datetime(zone.clone());
                let next = cron
                    .find_next_occurrence(&t, false)
                    .map_err(|_| Error::Invalid)?
                    .timestamp()
                    .as_millisecond();
                if next <= ms {
                    return Err(Error::Invalid);
                }
                Ok(next)
            }
        }
    }
    fn advance(&self, due: i64, now: i64) -> Result<i64, Error> {
        match &self.rule {
            Rule::Every(step) => {
                let elapsed = now.checked_sub(due).ok_or(Error::Invalid)?;
                now.checked_add(step - elapsed % step).ok_or(Error::Invalid)
            }
            Rule::Calendar(..) => self.next_after(now),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Tick {
    Idle,
    Skipped,
    Queued(String),
}
pub struct Scheduler {
    queue: Queue,
    name: String,
    schedule: Schedule,
}

impl Scheduler {
    pub async fn register(queue: Queue, name: &str, schedule: Schedule) -> Result<Self, Error> {
        if !valid_name(name) || name.len() > 90 {
            return Err(Error::Invalid);
        }
        let first = schedule.next_after(queue.now_ms())?;
        let spec: String=sqlx::query_scalar(
            "INSERT INTO rustra_schedules AS s(queue,name,specification,next_ms) VALUES($1,$2,$3,$4)
             ON CONFLICT(queue,name) DO UPDATE SET name=s.name RETURNING specification")
            .bind(queue.name()).bind(name).bind(&schedule.spec).bind(first).fetch_one(queue.pool()).await?;
        if spec != schedule.spec {
            return Err(Error::Conflict);
        }
        Ok(Self {
            queue,
            name: name.into(),
            schedule,
        })
    }

    /// Coalesce missed ticks into one. Drop a tick when the previous job
    /// has not finished. A full queue rolls back the cursor for a later poll.
    pub async fn tick(&self) -> Result<Tick, Error> {
        let mut tx = self.queue.pool().begin().await?;
        let now = self.queue.now_ms();
        let row:Option<(i64,bool)>=sqlx::query_as(
          "SELECT next_ms, EXISTS(SELECT 1 FROM rustra_jobs j WHERE j.queue=s.queue
               AND j.job_key=s.previous_key AND j.state IN ('running','pending'))
           FROM rustra_schedules s WHERE queue=$1 AND name=$2 AND next_ms<=$3 FOR UPDATE SKIP LOCKED")
          .bind(self.queue.name()).bind(&self.name).bind(now).fetch_optional(&mut *tx).await?;
        let Some((due, active)) = row else {
            return Ok(Tick::Idle);
        };
        let next = self.schedule.advance(due, now)?;
        let key = if active {
            None
        } else {
            let key = format!("schedule:{}:{due}", self.name);
            let event = Event::new(
                "rustra.schedule",
                1,
                &self.name,
                &serde_json::json!({"schedule":self.name,"due_ms":due}),
            )
            .map_err(|_| Error::Invalid)?;
            self.queue.enqueue_in(&mut tx, &key, &event).await?;
            Some(key)
        };
        sqlx::query("UPDATE rustra_schedules SET next_ms=$3,previous_key=coalesce($4,previous_key) WHERE queue=$1 AND name=$2")
          .bind(self.queue.name()).bind(&self.name).bind(next).bind(&key).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(key.map_or(Tick::Skipped, Tick::Queued))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ms(s: &str) -> i64 {
        s.parse::<Timestamp>().unwrap().as_millisecond()
    }
    #[test]
    fn new_york_gap_and_fold() {
        let gap = Schedule::cron("30 2 * * *", "America/New_York").unwrap();
        assert_eq!(
            gap.next_after(ms("2025-03-09T05:00:00Z")).unwrap(),
            ms("2025-03-09T07:00:00Z")
        );
        let fold = Schedule::cron("30 1 * * *", "America/New_York").unwrap();
        let first = fold.next_after(ms("2025-11-02T04:30:00Z")).unwrap();
        assert_eq!(first, ms("2025-11-02T05:30:00Z"));
        assert_eq!(fold.next_after(first).unwrap(), ms("2025-11-03T06:30:00Z"));
    }
    #[test]
    fn bounded_and_aligned() {
        assert!(Schedule::every(Duration::ZERO).is_err());
        assert!(Schedule::cron("bad", "UTC").is_err());
        assert!(Schedule::cron("* * * * *", "invalid/zone").is_err());
        let schedule = Schedule::every(Duration::from_millis(50)).unwrap();
        assert_eq!(schedule.advance(110, 321).unwrap(), 360);
        assert!(schedule.next_after(i64::MAX).is_err());
    }
}
