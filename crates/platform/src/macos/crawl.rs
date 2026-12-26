//! Walks a tree of folders, visiting several at a time.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use desilt_core::ports::PortError;

/// Calls `visit` for `start` and for every folder it reports, on up to `threads` threads,
/// and returns what each thread gathered.
pub(super) fn crawl<W: Default + Send>(
    start: PathBuf,
    threads: usize,
    visit: impl Fn(&Path, &mut W, &mut Vec<PathBuf>) + Sync,
) -> Result<Vec<W>, PortError> {
    let queue = Queue::new(start);
    thread::scope(|scope| {
        let work = || queue.work(&visit);
        let start_one = |_| thread::Builder::new().spawn_scoped(scope, work);
        // A thread that cannot be started costs speed only, as this one works as well.
        let others: Vec<_> = (1..threads).map(start_one).filter_map(Result::ok).collect();
        let mut gathered = vec![work()];
        let joined: Vec<_> = others.into_iter().map(|other| other.join()).collect();
        for worker in joined {
            // What it had found is gone, so the sum would be too small.
            let lost = |_| PortError::Other("a scanning thread failed".to_owned());
            gathered.push(worker.map_err(lost)?);
        }
        Ok(gathered)
    })
}

/// The folders still to visit, shared by the threads.
struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    folders: Vec<PathBuf>,
    /// How many folders are being visited, each of which may add more.
    busy: usize,
    /// A thread panicked, so the result is lost and the others may stop.
    lost: bool,
}

impl Queue {
    fn new(start: PathBuf) -> Queue {
        let state = State {
            folders: vec![start],
            busy: 0,
            lost: false,
        };
        Queue {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }
    }

    // A poisoned lock still guards a sound state: nothing under it can stop half way.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work<W: Default>(&self, visit: &impl Fn(&Path, &mut W, &mut Vec<PathBuf>)) -> W {
        let mut gathered = W::default();
        while let Some(mut job) = self.take() {
            visit(&job.folder, &mut gathered, &mut job.found);
        }
        gathered
    }

    /// The next folder to visit, waiting for one while others may still add some.
    fn take(&self) -> Option<Job<'_>> {
        let nothing_yet =
            |state: &mut State| state.folders.is_empty() && state.busy > 0 && !state.lost;
        let waited = self.changed.wait_while(self.lock(), nothing_yet);
        let mut state = waited.unwrap_or_else(PoisonError::into_inner);
        if state.lost {
            return None;
        }
        let folder = state.folders.pop()?;
        state.busy += 1;
        Some(Job {
            queue: self,
            folder,
            found: Vec::new(),
        })
    }
}

/// A folder being visited. Dropping it, also while panicking, lets the other threads go on.
struct Job<'a> {
    queue: &'a Queue,
    folder: PathBuf,
    found: Vec<PathBuf>,
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.lock();
        state.folders.append(&mut self.found);
        state.busy -= 1;
        state.lost |= thread::panicking();
        self.queue.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_panicking_worker_is_an_error_and_leaves_no_one_waiting() {
        let caller = thread::current().id();
        let both = Barrier::new(2);
        let visited = AtomicUsize::new(0);

        let visit = |folder: &Path, _: &mut (), found: &mut Vec<PathBuf>| {
            if folder == Path::new("root") {
                found.extend(["a", "b"].map(PathBuf::from));
                return;
            }
            visited.fetch_add(1, Ordering::Relaxed);
            // Each of the two threads holds one folder here.
            both.wait();
            assert!(thread::current().id() == caller, "the worker fails");
        };
        let answer = crawl(PathBuf::from("root"), 2, visit);

        assert!(matches!(answer, Err(PortError::Other(_))), "{answer:?}");
        assert_eq!(visited.load(Ordering::Relaxed), 2);
    }
}
