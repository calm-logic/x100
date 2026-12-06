use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedSender;
use ulid::Ulid;
use x100_core::id::JobId;
use x100_core::job::{Interval, Job, JobEvent, Schedule};
use x100_core::party::Actor;
use x100_core::time::{Clock, Timestamp};
use x100_store::EventLog;

use crate::error::Error;
use crate::host::JobHost;
use crate::step;

const LONGEST_SLEEP: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fired<D> {
    pub job: Job<D>,
    pub due: Timestamp,
    pub at: Timestamp,
}

pub struct Scheduler<S: JobHost> {
    log: EventLog<S>,
    clock: Arc<dyn Clock>,
    changed: Arc<Notify>,
    writer: Arc<Mutex<()>>,
}

impl<S: JobHost> Clone for Scheduler<S> {
    fn clone(&self) -> Self {
        Self {
            log: self.log.clone(),
            clock: self.clock.clone(),
            changed: self.changed.clone(),
            writer: self.writer.clone(),
        }
    }
}

impl<S: JobHost> Scheduler<S> {
    pub fn new(log: EventLog<S>, clock: Arc<dyn Clock>) -> Self {
        Self {
            log,
            clock,
            changed: Arc::new(Notify::new()),
            writer: Arc::new(Mutex::new(())),
        }
    }

    pub fn writer(&self) -> MutexGuard<'_, ()> {
        self.writer.lock().expect("job writer lock")
    }

    pub fn try_writer(&self) -> Option<MutexGuard<'_, ()>> {
        self.writer.try_lock().ok()
    }

    pub fn schedule(
        &self,
        by: Actor,
        when: Schedule,
        does: S::Does,
        minimum_repeat: Interval,
    ) -> Result<JobId, Error> {
        if let Schedule::Every { every, .. } = when
            && every.get() < minimum_repeat.get()
        {
            return Err(Error::RepeatTooShort {
                asked: every,
                minimum: minimum_repeat,
            });
        }
        let now = self.clock.now();
        let id = JobId::new(Ulid::from_parts(now.as_millis(), Ulid::generate().random()));
        self.log.append(by, S::scheduled(Job { id, when, does }))?;
        self.changed.notify_one();
        Ok(id)
    }

    pub fn schedule_after(
        &self,
        by: Actor,
        delay: Duration,
        does: S::Does,
        minimum_repeat: Interval,
    ) -> Result<JobId, Error> {
        let at = self.clock.now() + delay;
        self.schedule(by, Schedule::Once { at }, does, minimum_repeat)
    }

    pub fn cancel(&self, by: Actor, job: JobId) -> Result<(), Error> {
        self.log
            .append(by, S::job_event(job, JobEvent::Cancelled { by }))?;
        self.changed.notify_one();
        Ok(())
    }

    pub fn wake(&self) {
        self.changed.notify_one();
    }

    pub fn next_due(&self) -> Option<Timestamp> {
        self.log.with_state(|s| step::next_due(states(s)))
    }

    pub fn fire_due(&self, mut hand_over: impl FnMut(Fired<S::Does>)) -> Result<(), Error> {
        let now = self.clock.now();
        let due: Vec<(step::Due, Job<S::Does>)> = self.log.with_state(|s| {
            step::due(states(s), now)
                .into_iter()
                .filter_map(|d| {
                    let job = s.records().find(|r| r.job.id == d.job)?.job.clone();
                    Some((d, job))
                })
                .collect()
        });
        for (due, job) in due {
            let fired = {
                let _writer = self.writer();
                if !self
                    .log
                    .with_state(|s| s.runnable().any(|r| r.job.id == due.job))
                {
                    continue;
                }
                let event = S::job_event(due.job, JobEvent::Fired { at: now });
                self.log.append(Actor::Daemon, event)
            };
            match fired {
                Ok(_) => {}
                Err(x100_store::Error::Rejected(_)) => continue,
                Err(e) => return Err(e.into()),
            }
            hand_over(Fired {
                job,
                due: due.due,
                at: now,
            });
        }
        Ok(())
    }

    pub async fn run(self, out: UnboundedSender<Fired<S::Does>>) -> Result<(), Error> {
        loop {
            let pass = self.clone();
            let sink = out.clone();
            let closed = tokio::task::spawn_blocking(move || {
                let mut closed = false;
                pass.fire_due(|fired| closed |= sink.send(fired).is_err())?;
                Ok::<_, Error>(closed)
            })
            .await
            .expect("firing jobs panicked")?;
            if closed {
                return Ok(());
            }
            let wait = self.next_due().map_or(LONGEST_SLEEP, |due| {
                due.since(self.clock.now()).min(LONGEST_SLEEP)
            });
            tokio::select! {
                () = self.changed.notified() => {}
                () = tokio::time::sleep(wait) => {}
                () = out.closed() => return Ok(()),
            }
        }
    }
}

fn states<S: JobHost>(s: &S) -> impl Iterator<Item = (JobId, x100_core::job::JobState)> + '_ {
    s.runnable().map(|r| (r.job.id, r.state))
}
