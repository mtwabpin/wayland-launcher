//! Waits for a time on the clock: the next backup, a calendar that is to be read again. A computer that sleeps isn't woken: what was due
//! meanwhile comes right after. Between two times it costs nothing, and without a time there isn't even a thread.
use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create, timerfd_settime};
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Work = Box<dyn Fn() + Send>;

pub struct Alarm {
    name: &'static str,
    state: Mutex<State>,
}

enum State {
    /// Nobody has asked for a time yet.
    New(Option<Work>),
    Waits(Arc<Clock>),
}

struct Clock {
    timer: OwnedFd,
    ended: AtomicBool,
}

impl Clock {
    fn set(&self, at: Option<i64>) -> Result<(), String> {
        // Zero would switch it off, and so nothing before 1970 counts.
        let at = at.map_or(0, |at| at.max(1));
        let value = Timespec { tv_sec: at / 1000, tv_nsec: at % 1000 * 1_000_000 };
        let once = Itimerspec { it_interval: Timespec { tv_sec: 0, tv_nsec: 0 }, it_value: value };
        timerfd_settime(&self.timer, TimerfdTimerFlags::ABSTIME, &once).map(drop).map_err(|e| e.to_string())
    }
}

impl Alarm {
    /// `work` runs on a thread of its own, named like this, each time that a time has come. It may set the next one.
    pub fn new(name: &'static str, work: impl Fn() + Send + 'static) -> Alarm {
        Alarm { name, state: Mutex::new(State::New(Some(Box::new(work)))) }
    }

    /// The next time, in milliseconds since 1970, instead of the one before. In the past: at once. None: never.
    pub fn set(&self, at: Option<i64>) -> Result<(), String> {
        let mut state = crate::lock(&self.state);
        if let State::New(work) = &mut *state {
            if at.is_none() {
                return Ok(());
            }
            let timer = timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC).map_err(|e| e.to_string())?;
            let clock = Arc::new(Clock { timer, ended: AtomicBool::new(false) });
            let (own, given) = (clock.clone(), Arc::new(Mutex::new(work.take())));
            let taken = given.clone();
            let run = move || {
                let Some(work) = crate::lock(&taken).take() else { return };
                while rustix::io::retry_on_intr(|| rustix::io::read(&own.timer, &mut [0u8; 8])).is_ok()
                    && !own.ended.load(Ordering::Acquire)
                {
                    work();
                }
            };
            if let Err(e) = std::thread::Builder::new().name(self.name.into()).spawn(run) {
                *work = crate::lock(&given).take(); // For the next try.
                return Err(format!("there is no room for another thread: {e}"));
            }
            *state = State::Waits(clock);
        }
        let State::Waits(clock) = &*state else { return Ok(()) };
        clock.set(at)
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        if let State::Waits(clock) = &*crate::lock(&self.state) {
            clock.ended.store(true, Ordering::Release);
            let _ = clock.set(Some(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::{Duration, SystemTime};

    #[test]
    fn rings_when_it_is_time() {
        let now = || SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as i64;
        let (rang, rings) = channel();
        let alarm = Alarm::new("test", move || rang.send(now()).unwrap_or_default());
        alarm.set(None).unwrap();
        let at = now() + 150;
        alarm.set(Some(at)).unwrap();
        assert!(rings.recv_timeout(Duration::from_secs(10)).unwrap() >= at);
        // Not twice, and not when it was called off.
        alarm.set(Some(now() + 100)).unwrap();
        alarm.set(None).unwrap();
        assert_eq!(rings.recv_timeout(Duration::from_millis(300)), Err(RecvTimeoutError::Timeout));
        // What has passed comes at once.
        alarm.set(Some(-5)).unwrap();
        rings.recv_timeout(Duration::from_secs(10)).unwrap();
        // Its thread ends with it.
        drop(alarm);
        assert_eq!(rings.recv_timeout(Duration::from_secs(10)), Err(RecvTimeoutError::Disconnected));
    }
}
