//! The keyring asks the user in a window of its own, but the launcher has the keyboard. So it hides first, and comes back afterwards.
use super::{Engine, Event};
use crate::secrets::Secrets;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long the window may take to hide, or to come back.
const WINDOW: Duration = Duration::from_secs(1);
/// Nobody reads a question and answers it as quickly as this. What failed sooner never asked.
const ANSWER: Duration = Duration::from_millis(500);

impl Engine {
    /// Does something with the secrets of this owner, with the window hidden if the user will be asked. For a command or a page, on a thread that may
    /// wait for minutes. The number is the press for a page that comes after it, 0 if the window didn't come back. None: the user didn't unlock the
    /// keyring, or said no, so the window stays away, and the caller tells them in a notification that nothing has changed.
    pub fn with_keyring<T>(
        &self,
        secrets: &dyn Secrets,
        owner: &str,
        press: u64,
        work: impl FnOnce() -> Result<T, String>,
    ) -> (Result<T, String>, Option<u64>) {
        self.aside(press, || secrets.locked(owner).unwrap_or(false), work)
    }
    /// The same for something that removes secrets: some keyrings ask before that, also when nothing is locked.
    pub fn out_of_keyring<T>(
        &self,
        secrets: &dyn Secrets,
        owner: &str,
        press: u64,
        work: impl FnOnce() -> Result<T, String>,
    ) -> (Result<T, String>, Option<u64>) {
        self.aside(press, || secrets.confirms() || secrets.locked(owner).unwrap_or(false), work)
    }
    fn aside<T>(&self, press: u64, asks: impl Fn() -> bool, work: impl FnOnce() -> Result<T, String>) -> (Result<T, String>, Option<u64>) {
        if !self.visible() || !asks() {
            return (work(), Some(press));
        }
        self.send(Event::Hide);
        let began = Instant::now();
        // Not only until it is hidden: a provider that is told late would close the page that comes next.
        while (self.visible.load(Ordering::SeqCst) || self.closing.load(Ordering::SeqCst) > 0) && began.elapsed() < WINDOW {
            std::thread::sleep(Duration::from_millis(5));
        }
        let began = Instant::now();
        let result = work();
        if result.is_err() && began.elapsed() > ANSWER && asks() {
            return (result, None);
        }
        let (shown, wait) = std::sync::mpsc::sync_channel(1);
        self.send(Event::Reveal(shown));
        (result, Some(wait.recv_timeout(WINDOW).unwrap_or(0)))
    }
}
