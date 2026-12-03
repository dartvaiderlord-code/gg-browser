//! Microtasks run at checkpoints. A Windows timer wakes the page for the next macrotask.
use boa_engine::{
    Context, JsResult,
    job::{IntervalJob, Job, JobExecutor, SimpleJobExecutor, TimeoutJob},
};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

enum Timer {
    Once(TimeoutJob),
    Repeating(IntervalJob),
}
impl Timer {
    fn cancelled(&self) -> bool {
        match self {
            Self::Once(job) => job.cancelled(),
            Self::Repeating(job) => job.cancelled(),
        }
    }
}

#[derive(Default)]
pub(super) struct Jobs {
    microtasks: Rc<SimpleJobExecutor>,
    timers: RefCell<Vec<(Instant, Timer)>>,
}

impl Jobs {
    fn schedule(&self, ms: u64, timer: Timer) {
        let delay = Duration::from_millis(ms.clamp(1, i32::MAX as u64));
        self.timers
            .borrow_mut()
            .push((Instant::now() + delay, timer));
    }

    pub fn next_ms(&self) -> Option<u64> {
        let mut timers = self.timers.borrow_mut();
        timers.retain(|(_, job)| !job.cancelled());
        let next = timers.iter().map(|(due, _)| due).min()?;
        Some(next.saturating_duration_since(Instant::now()).as_millis() as u64 + 1)
    }

    pub fn tick(&self, ctx: &mut Context) -> JsResult<()> {
        let now = Instant::now();
        let mut pending = self.timers.take();
        pending.sort_by_key(|(due, _)| *due);
        let future = pending.split_off(pending.partition_point(|(due, _)| *due <= now));
        *self.timers.borrow_mut() = future;
        let mut result = Ok(());
        for (_, timer) in pending {
            if timer.cancelled() {
                continue;
            }
            let callback = match timer {
                Timer::Once(job) => job.call(ctx),
                Timer::Repeating(job) => {
                    let result = job.call(ctx);
                    if !job.cancelled() {
                        self.schedule(job.interval().as_millis(), Timer::Repeating(job));
                    }
                    result
                }
            };
            if let Err(e) = callback {
                result = Err(e);
            }
            if let Err(e) = self.microtasks.clone().run_jobs(ctx) {
                result = Err(e);
            }
        }
        result
    }
}
impl JobExecutor for Jobs {
    fn enqueue_job(self: Rc<Self>, job: Job, ctx: &mut Context) {
        match job {
            Job::TimeoutJob(job) => self.schedule(job.timeout().as_millis(), Timer::Once(job)),
            Job::IntervalJob(job) => {
                self.schedule(job.interval().as_millis(), Timer::Repeating(job))
            }
            other => self.microtasks.clone().enqueue_job(other, ctx),
        }
    }

    fn run_jobs(self: Rc<Self>, ctx: &mut Context) -> JsResult<()> {
        self.microtasks.clone().run_jobs(ctx)
    }
}
