//! Works on several jobs at the same time, ahead of being asked for each.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::vec;

/// Jobs under way, and what came of those that are done.
///
/// Dropping it stops the threads after the job that each is at.
pub(crate) struct Ahead<J, R> {
    results: Receiver<(J, R)>,
    done: HashMap<J, R>,
}

impl<J: Eq + Hash + Send + 'static, R: Send + 'static> Ahead<J, R> {
    /// Begins to `work` on `jobs`, in their order, on up to `threads` threads.
    pub(crate) fn start(
        jobs: Vec<J>,
        threads: usize,
        work: impl Fn(&J) -> R + Send + Sync + 'static,
    ) -> Ahead<J, R> {
        let threads = threads.min(jobs.len());
        let shared = Arc::new((Mutex::new(jobs.into_iter()), work));
        let (sender, results) = mpsc::channel();
        for _ in 0..threads {
            let (shared, sender) = (Arc::clone(&shared), sender.clone());
            let work = move || work_through(&shared.0, &shared.1, &sender);
            // Without a thread its jobs are left undone, which `take` says.
            let _ = thread::Builder::new().spawn(work);
        }
        let done = HashMap::new();
        Ahead { results, done }
    }

    /// Waits for what came of `job`. `None` when no thread did it, or it was taken before.
    pub(crate) fn take(&mut self, job: &J) -> Option<R> {
        loop {
            if let Some(result) = self.done.remove(job) {
                return Some(result);
            }
            // It ends when all threads have.
            let (other, result) = self.results.recv().ok()?;
            self.done.insert(other, result);
        }
    }
}

/// What one thread does until no job is left, or nobody asks any more.
fn work_through<J, R>(
    jobs: &Mutex<vec::IntoIter<J>>,
    work: &impl Fn(&J) -> R,
    results: &Sender<(J, R)>,
) {
    let next = || jobs.lock().unwrap_or_else(PoisonError::into_inner).next();
    while let Some(job) = next() {
        let result = work(&job);
        if results.send((job, result)).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;

    #[test]
    fn gives_each_job_its_own_result_in_any_order() {
        let mut ahead = Ahead::start((0..50).collect(), 4, |job| job * 10);

        for job in (0..50).rev() {
            assert_eq!(ahead.take(&job), Some(job * 10));
        }
    }

    // Each job waits for the other, so one after the other would never end.
    #[test]
    fn works_on_two_jobs_at_the_same_time() {
        let both = Barrier::new(2);
        let mut ahead = Ahead::start(vec![1, 2], 2, move |_| both.wait().is_leader());

        let led = [ahead.take(&1), ahead.take(&2)];

        assert_eq!(led.iter().filter(|led| **led == Some(true)).count(), 1);
    }

    #[test]
    fn says_when_nobody_did_a_job() {
        let mut ahead = Ahead::start(vec![1], 0, |job| *job);
        assert_eq!(ahead.take(&1), None);

        let mut ahead = Ahead::start(vec![1], 1, |job| *job);
        assert_eq!(ahead.take(&2), None);
        assert_eq!(ahead.take(&1), Some(1));
        assert_eq!(ahead.take(&1), None);
    }

    #[test]
    fn a_job_that_panics_leaves_the_others_their_results() {
        let work = |job: &i32| {
            assert_ne!(*job, 1, "on purpose");
            *job
        };
        let mut ahead = Ahead::start(vec![1, 2, 3], 2, work);

        assert_eq!(ahead.take(&1), None);
        assert_eq!(ahead.take(&2), Some(2));
        assert_eq!(ahead.take(&3), Some(3));
    }
}
