// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A session's blocking file reads, off the async executor and within the session's idle
//! deadline. They are of two kinds (`Reach`): the listing and the read of the seat's session
//! folder (`folder.rs`), and the walks of paths the agent names, those of a permission ask
//! (`anchor.rs`) and an image request's references (`image_requests.rs`).
//!
//! Each read runs on a named thread of its own, never on Tokio's blocking pool, whose started
//! tasks a runtime waits for as it shuts down. Its answer is awaited within the session's idle
//! deadline. Past it nothing waits for that thread, neither the session nor the runtime as it
//! shuts down; its late answer is dropped, and the read counts as one that failed. Under a
//! paused clock (`tokio::time::pause`) the runtime moves to the deadline as soon as it is idle,
//! so there a read that takes any real time is late at once.
//!
//! Each kind has its own stall and its own bound. Once a read of a kind did not answer in time,
//! the session starts no other read of that kind: each later one counts as one that failed, at
//! once, so a session waits one deadline per kind at most, two in all. The other kind reads on.
//! The process holds at most `MAX_FOLDER_READS` folder reads and `MAX_NAMED_WALKS` walks of
//! named paths at once, those past their deadline included: past that, a read of that kind is
//! not started either.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The most reads of seat session folders the process runs at once, those past their deadline
/// included: a folder read past this bound is not started, and counts as one that failed.
const MAX_FOLDER_READS: usize = 16;

/// The most walks of paths an agent names the process runs at once, those past their deadline
/// included: a walk past this bound is not started, and counts as one that failed. With
/// [`MAX_FOLDER_READS`], the process holds 64 read threads at most.
const MAX_NAMED_WALKS: usize = 48;

/// The folder reads the process runs now.
static FOLDER_READS: AtomicUsize = AtomicUsize::new(0);

/// The walks of named paths the process runs now.
static NAMED_WALKS: AtomicUsize = AtomicUsize::new(0);

/// What a read looks at: each kind has its own stall in a session and its own bound in the
/// process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// The seat's session folder: its listing before the first prompt, its read after the last
    /// turn.
    Folder,
    /// Paths the agent names: those of a permission ask, an image request's references.
    Named,
}

impl Reach {
    /// The reads of this kind the process runs now, and the most it runs at once.
    fn count(self) -> (&'static AtomicUsize, usize) {
        match self {
            Self::Folder => (&FOLDER_READS, MAX_FOLDER_READS),
            Self::Named => (&NAMED_WALKS, MAX_NAMED_WALKS),
        }
    }
}

/// Why a read was not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unstarted {
    /// A read of its kind in the session did not answer in time.
    Stalled,
    /// The process already runs the most reads of its kind.
    Crowded,
}

impl Unstarted {
    /// Why a walk of named paths was not started, in the words a location's marker carries.
    pub(super) const fn walk_words(self) -> &'static str {
        match self {
            Self::Stalled => {
                "the walk was not started: an earlier walk of this session did not answer in time"
            }
            Self::Crowded => {
                "the walk was not started: the process already runs its 48 walks of named paths"
            }
        }
    }
}

/// How a read run off the executor ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Walked<T> {
    /// It answered within the deadline.
    Done(T),
    /// It did not answer within the deadline.
    Late,
    /// Its thread could not start, or ended without answering.
    Failed,
    /// It was not started, for the reason it carries.
    Skipped(Unstarted),
}

impl<T> Walked<T> {
    /// The answer, when the read gave one in time.
    pub(super) fn done(self) -> Option<T> {
        match self {
            Self::Done(value) => Some(value),
            Self::Late | Self::Failed | Self::Skipped(_) => None,
        }
    }
}

/// A session's reads: its idle deadline, and for each kind whether a read of it did not answer
/// in time.
#[derive(Debug)]
pub(crate) struct Walks {
    idle: Duration,
    folder_stalled: bool,
    named_stalled: bool,
}

impl Walks {
    /// The reads of a session whose idle deadline is `idle`.
    pub(crate) const fn new(idle: Duration) -> Self {
        Self {
            idle,
            folder_stalled: false,
            named_stalled: false,
        }
    }

    /// Whether a read of kind `reach` did not answer in time.
    fn stalled(&mut self, reach: Reach) -> &mut bool {
        match reach {
            Reach::Folder => &mut self.folder_stalled,
            Reach::Named => &mut self.named_stalled,
        }
    }

    /// `work`, a read of kind `reach`, off the executor within the session's idle deadline (see
    /// the module doc). A read that does not answer in time stops the session's later reads of
    /// its kind.
    pub(crate) async fn run<T: Send + 'static>(
        &mut self,
        reach: Reach,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Walked<T> {
        if *self.stalled(reach) {
            return Walked::Skipped(Unstarted::Stalled);
        }
        let (live, max) = reach.count();
        let walked = off_the_executor(live, max, self.idle, work).await;
        *self.stalled(reach) |= matches!(walked, Walked::Late);
        walked
    }
}

#[cfg(test)]
impl Walks {
    /// Give the session's later reads the deadline `idle`: a test makes a read late on a short
    /// deadline, then reads for real on a long one.
    pub(super) const fn set_idle(&mut self, idle: Duration) {
        self.idle = idle;
    }
}

/// A read thread counted in its kind's count until it ends.
struct Held(&'static AtomicUsize);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One more thread counted in `live`, unless it counts `max` already.
fn hold(live: &'static AtomicUsize, max: usize) -> Option<Held> {
    live.fetch_update(Ordering::AcqRel, Ordering::Acquire, |now| {
        (now < max).then_some(now + 1)
    })
    .ok()
    .map(|_| Held(live))
}

/// `work` on a thread of its own, counted in `live` until it ends, its answer awaited within
/// `idle`; not started when `live` counts `max` threads already. A thread that has not answered
/// by then is detached: nothing waits for it, and its late answer is dropped.
async fn off_the_executor<T: Send + 'static>(
    live: &'static AtomicUsize,
    max: usize,
    idle: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Walked<T> {
    let Some(held) = hold(live, max) else {
        return Walked::Skipped(Unstarted::Crowded);
    };
    let (answer, answered) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("nika-session-read".to_owned())
        .spawn(move || {
            // Counted until the thread ends, an unwinding one included.
            let _held = held;
            // The receiver is gone once the deadline passed: the answer is dropped then.
            let _ = answer.send(work());
        });
    if thread.is_err() {
        return Walked::Failed;
    }
    match tokio::time::timeout(idle, answered).await {
        Ok(Ok(value)) => Walked::Done(value),
        Ok(Err(_)) => Walked::Failed,
        Err(_) => Walked::Late,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::{
        FOLDER_READS, MAX_FOLDER_READS, MAX_NAMED_WALKS, NAMED_WALKS, Reach, Unstarted, Walked,
        Walks, off_the_executor,
    };

    /// A read of `reach` that `walks` runs and that never answers until the returned sender is
    /// dropped or sent on.
    async fn blocked(
        walks: &mut Walks,
        reach: Reach,
    ) -> (Walked<bool>, std::sync::mpsc::Sender<()>) {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        (walks.run(reach, move || wait.recv().is_ok()).await, release)
    }

    /// A read of `reach` that `walks` runs and that notes it started; the flag says whether it
    /// did.
    async fn noted(walks: &mut Walks, reach: Reach) -> (Walked<()>, bool) {
        let started = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&started);
        let walked = walks
            .run(reach, move || seen.store(true, Ordering::SeqCst))
            .await;
        (walked, started.load(Ordering::SeqCst))
    }

    /// A read that answers in time is done, and the session reads on, of either kind.
    #[tokio::test]
    async fn a_read_that_answers_in_time_is_done() {
        let mut walks = Walks::new(Duration::from_secs(30));
        assert_eq!(walks.run(Reach::Named, || 7).await, Walked::Done(7));
        assert_eq!(walks.run(Reach::Folder, || 8).await, Walked::Done(8));
        assert_eq!(walks.run(Reach::Named, || 9).await, Walked::Done(9));
    }

    /// A walk of named paths that does not answer in time is late, its thread not waited for;
    /// the session starts no other walk of named paths then, but still reads its folder.
    #[tokio::test]
    async fn a_late_walk_of_named_paths_leaves_the_folder_reads() {
        let mut walks = Walks::new(Duration::from_millis(20));
        let (late, release) = blocked(&mut walks, Reach::Named).await;
        assert_eq!(late, Walked::Late);
        let (next, started) = noted(&mut walks, Reach::Named).await;
        assert_eq!(next, Walked::Skipped(Unstarted::Stalled));
        assert!(!started, "no walk started");
        walks.set_idle(Duration::from_secs(30));
        assert_eq!(walks.run(Reach::Folder, || 5).await, Walked::Done(5));
        drop(release);
    }

    /// A folder read that does not answer in time stops the session's later folder reads, and
    /// leaves its walks of named paths.
    #[tokio::test]
    async fn a_late_folder_read_leaves_the_walks_of_named_paths() {
        let mut walks = Walks::new(Duration::from_millis(20));
        let (late, release) = blocked(&mut walks, Reach::Folder).await;
        assert_eq!(late, Walked::Late);
        let (next, started) = noted(&mut walks, Reach::Folder).await;
        assert_eq!(next, Walked::Skipped(Unstarted::Stalled));
        assert!(!started, "no folder read started");
        walks.set_idle(Duration::from_secs(30));
        assert_eq!(walks.run(Reach::Named, || 6).await, Walked::Done(6));
        drop(release);
    }

    /// A session waits one deadline per kind at most, two in all: once a read of each kind was
    /// late, every later read is skipped at once, whatever their number.
    #[tokio::test(start_paused = true)]
    async fn a_session_waits_two_deadlines_at_most() {
        let idle = Duration::from_millis(20);
        let mut walks = Walks::new(idle);
        let start = tokio::time::Instant::now();
        let (named, release_named) = blocked(&mut walks, Reach::Named).await;
        let (folder, release_folder) = blocked(&mut walks, Reach::Folder).await;
        assert_eq!((named, folder), (Walked::Late, Walked::Late));
        for reach in [Reach::Named, Reach::Folder, Reach::Named, Reach::Folder] {
            let (next, started) = noted(&mut walks, reach).await;
            assert_eq!(next, Walked::Skipped(Unstarted::Stalled));
            assert!(!started, "no read started");
        }
        // Each late read costs one deadline, exactly, under the paused clock.
        assert_eq!(start.elapsed(), idle * 2);
        drop((release_named, release_folder));
    }

    /// A read whose thread ends without answering has failed, without waiting for the
    /// deadline; it does not stop the session's later reads of its kind.
    #[tokio::test]
    async fn a_read_that_ends_without_answering_has_failed() {
        let mut walks = Walks::new(Duration::from_secs(30));
        let failed = walks
            .run(Reach::Named, || -> u8 {
                std::panic::resume_unwind(Box::new("no answer"))
            })
            .await;
        assert_eq!(failed, Walked::Failed);
        assert_eq!(walks.run(Reach::Named, || 9).await, Walked::Done(9));
    }

    /// A runtime dropped while a read past its deadline is still blocked does not wait for it:
    /// the read's thread is none of the runtime's (a read on its blocking pool would hold the
    /// drop until it answered).
    #[test]
    fn a_runtime_drops_without_waiting_for_a_late_read() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let mut walks = Walks::new(Duration::from_millis(20));
        let late = runtime.block_on(walks.run(Reach::Named, move || wait.recv().is_ok()));
        assert_eq!(late, Walked::Late);
        let (dropped, done) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("nika-test-runtime-drop".to_owned())
            .spawn(move || {
                drop(runtime);
                let _ = dropped.send(());
            })
            .expect("a thread");
        let finished = done.recv_timeout(Duration::from_secs(5));
        // Released whatever the drop did, so no thread outlives the test.
        let _ = release.send(());
        assert_eq!(finished, Ok(()), "the drop waited for the late read");
    }

    /// A count bounds the read threads of its kind alive at once, a late one included: past it
    /// a read is not started, and a thread is counted until it ends.
    #[tokio::test]
    async fn past_its_bound_a_read_is_not_started() {
        static LIVE: AtomicUsize = AtomicUsize::new(0);
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let short = Duration::from_millis(20);
        let late = off_the_executor(&LIVE, 1, short, move || wait.recv().is_ok()).await;
        assert_eq!(late, Walked::Late);
        assert_eq!(LIVE.load(Ordering::Acquire), 1);
        let started = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&started);
        let idle = Duration::from_secs(30);
        let refused =
            off_the_executor(&LIVE, 1, idle, move || seen.store(true, Ordering::SeqCst)).await;
        assert_eq!(refused, Walked::Skipped(Unstarted::Crowded));
        assert!(!started.load(Ordering::SeqCst), "no read started");
        release.send(()).expect("the late read still waits");
        for _ in 0..5_000 {
            if LIVE.load(Ordering::Acquire) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(
            LIVE.load(Ordering::Acquire),
            0,
            "the ended thread is no longer counted"
        );
        assert_eq!(
            off_the_executor(&LIVE, 1, idle, || 3).await,
            Walked::Done(3)
        );
    }

    /// Each kind is counted in its own count and bounded by its own bound: the folder reads by
    /// the 16 folder reads, the walks of named paths by the 48 walks.
    #[test]
    fn each_kind_has_its_own_count_and_bound() {
        let (folder, folder_max) = Reach::Folder.count();
        let (named, named_max) = Reach::Named.count();
        assert!(
            std::ptr::eq(folder, &raw const FOLDER_READS),
            "the folder reads are counted in their own count"
        );
        assert!(
            std::ptr::eq(named, &raw const NAMED_WALKS),
            "the walks of named paths are counted in their own count"
        );
        assert_eq!((folder_max, named_max), (MAX_FOLDER_READS, MAX_NAMED_WALKS));
        assert_eq!((folder_max, named_max), (16, 48));
    }

    /// The two bounds hold 64 read threads in all, and the words of a walk not started name
    /// the bound of named paths as it is.
    #[test]
    fn the_bounds_and_their_words() {
        assert_eq!(MAX_FOLDER_READS + MAX_NAMED_WALKS, 64);
        let crowded = format!(
            "the walk was not started: the process already runs its {MAX_NAMED_WALKS} walks of \
             named paths"
        );
        assert_eq!(Unstarted::Crowded.walk_words(), crowded);
        assert_eq!(
            Unstarted::Stalled.walk_words(),
            "the walk was not started: an earlier walk of this session did not answer in time"
        );
    }
}
