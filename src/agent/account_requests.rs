//! Independent, bounded result slots for the portable private-account UI.
//! Account replies must never be confused with a concurrent ID change or login.
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

const LIMIT: usize = 32;
const MAX_AGE: Duration = Duration::from_secs(30);
const FAILED: &str = "Account request failed";

#[derive(Default)]
pub(crate) struct Requests {
    sequence: u64,
    replies: HashMap<u64, (Instant, Receiver<String>)>,
}

impl Requests {
    pub(crate) fn start(&mut self, work: impl FnOnce() -> Option<String> + Send + 'static) -> String {
        self.replies.retain(|_, (time, _)| time.elapsed() < MAX_AGE);
        if self.replies.len() >= LIMIT {
            return String::new();
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        if std::thread::Builder::new()
            .spawn(move || {
                let text = work().filter(|s| s != " ").unwrap_or_else(|| FAILED.to_owned());
                let _ = sender.send(text);
            })
            .is_err()
        {
            return String::new();
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.replies.insert(self.sequence, (Instant::now(), receiver));
        self.sequence.to_string()
    }

    pub(crate) fn poll(&mut self, request: &str) -> String {
        let Ok(id) = request.parse::<u64>() else { return FAILED.into() };
        let Some((started, receiver)) = self.replies.get(&id) else { return FAILED.into() };
        let value = match receiver.try_recv() {
            Ok(text) => text,
            Err(TryRecvError::Empty) if started.elapsed() < MAX_AGE => return " ".into(),
            Err(_) => FAILED.into(),
        };
        self.replies.remove(&id);
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn result(jobs: &mut Requests, id: &str) -> String {
        let started = Instant::now();
        loop {
            let text = jobs.poll(id);
            if text != " " { return text; }
            assert!(started.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn replies_are_isolated_and_consumed_once() {
        let mut jobs = Requests::default();
        let (tx, rx) = mpsc::channel();
        let old = jobs.start(move || rx.recv().ok());
        let new = jobs.start(|| Some("new".into()));
        assert_ne!(old, new);
        assert_eq!(result(&mut jobs, &new), "new");
        assert_eq!(jobs.poll(&old), " ");
        tx.send("old".into()).unwrap();
        assert_eq!(result(&mut jobs, &old), "old");
        for key in [&old[..], &new[..], "", "invalid"] {
            assert_eq!(jobs.poll(key), FAILED);
        }
    }

    #[test]
    fn capacity_and_expiration_are_bounded() {
        let mut jobs = Requests::default();
        for _ in 0..LIMIT {
            assert!(!jobs.start(|| None).is_empty());
        }
        assert!(jobs.start(|| None).is_empty());
        for (start, _) in jobs.replies.values_mut() { *start -= MAX_AGE; }
        let id = jobs.start(|| Some(" ".into()));
        assert_eq!(jobs.replies.len(), 1);
        assert_eq!(result(&mut jobs, &id), FAILED);
    }
}
