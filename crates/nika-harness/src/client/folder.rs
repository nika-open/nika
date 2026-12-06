// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The session folder on the agent path (spec 02 §Harness images · spec 17 §Harness image
//! folder reads): for a task that declares `images:` on a row whose application keeps a
//! session's images in a folder of its own (`crate::session_folder`), the session
//!
//! - judges the id the application gives when the session opens: an id that is not one plain
//!   path component sends the read's frame at once (`session_id_refused`), and, under `save:`,
//!   ends the session before any prompt, which the consumer reads as `NIKA-AGENT-007`; without
//!   `save:` the turn runs and the folder is not read;
//! - lists the folder and notes the time just before the first prompt;
//! - once its last turn ended, and before the session is closed, reads the folder when every
//!   turn ran, then sends what the read found ([`HarnessEvent::ImageFolderRead`]) and one
//!   [`HarnessEvent::ImageObserved`] per image it took, in that order, each naming the session's
//!   image request when it made exactly one (`image_requests.rs`); a turn that did not run
//!   (failed, stopped, or ended otherwise than `end_turn`) reads nothing and sends the frame
//!   `turn_not_run`, and its own failure stays the task's.
//!
//! The listing and the read are blocking file I/O, the session's folder reads (`walk.rs`): one
//! that does not answer within the session's idle deadline, could not finish, or is not started
//! (an earlier folder read of the session did not answer in time, or the process already runs
//! its folder reads) reads as `unreadable`. A walk of the paths the agent names does not stop
//! them. Every beat is best effort, as every beat: a stream no one reads drops them.

use nika_kernel::ai::harness::{
    DeclaredImages, FolderReadState, HarnessError, HarnessEvent, HarnessFolderRead, HarnessImage,
    HarnessOutcome, HarnessPromptImage, HarnessRequest, HarnessStopReason,
};
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;
use super::walk::{Reach, Walks};
use crate::session_folder::{Before, SessionFolder, plain_component};

/// A session whose folder is read after its turns.
pub(super) struct FolderWatch {
    folder: SessionFolder,
    declared: DeclaredImages,
    session_id: String,
    /// The listing just before the first prompt, once taken.
    before: Option<Before>,
}

impl FolderWatch {
    /// List the folder and note the time, one of the session's `walks`. A listing that did not
    /// answer in time, could not finish, or was not started is no listing: the read after the
    /// turns refuses.
    async fn list(&mut self, walks: &mut Walks) {
        let (folder, id) = (self.folder.clone(), self.session_id.clone());
        self.before = walks
            .run(Reach::Folder, move || folder.before(&id))
            .await
            .done();
    }

    /// What reading the folder after the turns found, and the images it took, the read one of
    /// the session's `walks`: `turn_not_run` unless every turn `ran`, and `unreadable` without
    /// a listing or for a read that did not answer in time, could not finish, or was not
    /// started. `delivered` are the images the session delivered, `prompt_images` those sent
    /// with its prompt.
    async fn read(
        self,
        walks: &mut Walks,
        ran: bool,
        delivered: Vec<HarnessImage>,
        prompt_images: Vec<HarnessPromptImage>,
    ) -> (HarnessFolderRead, Vec<HarnessImage>) {
        let seat = self.folder.seat.clone();
        let unread = |state| (HarnessFolderRead::unread(seat.clone(), state), Vec::new());
        if !ran {
            return unread(FolderReadState::TurnNotRun);
        }
        let Some(before) = self.before else {
            return unread(FolderReadState::Unreadable);
        };
        let (folder, id, declared) = (self.folder, self.session_id, self.declared);
        let read = move || folder.read(&id, &before, declared, &delivered, &prompt_images);
        let found = walks.run(Reach::Folder, read).await.done();
        found.unwrap_or_else(|| unread(FolderReadState::Unreadable))
    }
}

/// Whether a turn's outcome is a turn that ran: answered `end_turn`. A turn the route reads as
/// not run never reaches here: it fails (`wire::unreported_failure`).
pub(super) fn turn_ran(outcome: &HarnessOutcome) -> bool {
    outcome.stop_reason == Some(HarnessStopReason::EndTurn)
}

/// Why a session under `save:` ended before its first prompt: its id names no folder.
fn refused_id() -> HarnessError {
    HarnessError::Refused {
        reason: "the task declares `images: { save: }` and the session's id is not one plain \
                 path component, so its session folder cannot be read; no prompt was sent"
            .to_owned(),
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Judge the id of the session that just opened, for a task that declares `images:` on a
    /// row with a session folder. A refused id sends the read's frame now and arms no read;
    /// under `save:` it is the session's failure, before any prompt.
    pub(super) async fn watch_folder(
        &mut self,
        request: &HarnessRequest,
        session_id: &str,
    ) -> Result<(), HarnessError> {
        let (Some(folder), Some(declared)) = (self.session_folder.take(), request.declared_images)
        else {
            return Ok(());
        };
        if plain_component(session_id) {
            self.folder = Some(FolderWatch {
                folder,
                declared,
                session_id: session_id.to_owned(),
                before: None,
            });
            return Ok(());
        }
        let refused = HarnessFolderRead::unread(folder.seat, FolderReadState::SessionIdRefused);
        self.send_folder_read(refused).await;
        if declared == DeclaredImages::Save {
            return Err(refused_id());
        }
        Ok(())
    }

    /// List the folder and note the time, just before the first prompt.
    pub(super) async fn list_folder(&mut self) {
        if let Some(watch) = self.folder.as_mut() {
            watch.list(&mut self.walks).await;
        }
    }

    /// Once the last turn ended and before the session closes: read the folder when every turn
    /// `ran`, and send what the read found, then each image it took.
    pub(super) async fn read_folder(&mut self, request: &HarnessRequest, ran: bool) {
        let Some(watch) = self.folder.take() else {
            return;
        };
        let (delivered, prompt_images) = (self.media.images(), request.images.clone());
        let (read, images) = watch
            .read(&mut self.walks, ran, delivered, prompt_images)
            .await;
        self.send_folder_read(read).await;
        // Every call of the session was sent by now (each turn's end sends the calls still
        // open): an image names the request when the session made exactly one.
        let request = self.image_requests.only().map(str::to_owned);
        for mut image in images {
            if let Some(folder) = image.folder.as_mut() {
                folder.request_tool_call_id.clone_from(&request);
            }
            let _ = self
                .event_tx
                .send(Ok(HarnessEvent::ImageObserved {
                    image: Box::new(image),
                }))
                .await;
        }
    }

    /// A session that ends with an error once its folder was watched reads nothing: its turn
    /// did not run.
    pub(super) async fn folder_not_run(&mut self) {
        if let Some(watch) = self.folder.take() {
            let unread = HarnessFolderRead::unread(watch.folder.seat, FolderReadState::TurnNotRun);
            self.send_folder_read(unread).await;
        }
    }

    async fn send_folder_read(&mut self, read: HarnessFolderRead) {
        let _ = self
            .event_tx
            .send(Ok(HarnessEvent::ImageFolderRead {
                read: Box::new(read),
            }))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nika_kernel::ai::harness::{DeclaredImages, FolderReadState, HarnessFolderRead};

    use super::FolderWatch;
    use crate::client::walk::{Reach, Walked, Walks};
    use crate::session_folder::SessionFolder;

    /// A watch on session `s1`'s folder below `home`, the folder created, not yet listed.
    fn watch(home: &std::path::Path) -> FolderWatch {
        std::fs::create_dir_all(home.join("brain/s1")).expect("the session folder");
        FolderWatch {
            folder: SessionFolder {
                seat: "antigravity".to_owned(),
                home: home.to_path_buf(),
                below_home: "brain",
            },
            declared: DeclaredImages::Save,
            session_id: "s1".to_owned(),
            before: None,
        }
    }

    /// Make one read of kind `reach` late, as on a mount that never answers; `drop` the sender
    /// it returns to let that read's thread end.
    async fn stall(walks: &mut Walks, reach: Reach) -> std::sync::mpsc::Sender<()> {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        assert_eq!(
            walks.run(reach, move || wait.recv().is_ok()).await,
            Walked::Late
        );
        release
    }

    /// A walk of the paths the agent names that did not answer in time leaves the folder
    /// reads: the folder is listed, and read after the turns.
    #[tokio::test]
    async fn a_late_walk_of_named_paths_leaves_the_folder_read() {
        let home = tempfile::tempdir().expect("a home");
        let mut walks = Walks::new(Duration::from_millis(20));
        let release = stall(&mut walks, Reach::Named).await;
        walks.set_idle(Duration::from_secs(30));
        let mut watch = watch(home.path());
        watch.list(&mut walks).await;
        assert!(watch.before.is_some(), "listed");
        let (read, images) = watch.read(&mut walks, true, Vec::new(), Vec::new()).await;
        assert_eq!(read.state, FolderReadState::Read);
        assert!(images.is_empty(), "the folder holds no image");
        drop(release);
    }

    /// Listed and read within the session's idle deadline, the folder reads.
    #[tokio::test]
    async fn a_folder_listed_and_read_in_time_is_read() {
        let home = tempfile::tempdir().expect("a home");
        let mut walks = Walks::new(Duration::from_secs(30));
        let mut watch = watch(home.path());
        watch.list(&mut walks).await;
        assert!(watch.before.is_some(), "listed");
        let (read, images) = watch.read(&mut walks, true, Vec::new(), Vec::new()).await;
        assert_eq!(read.state, FolderReadState::Read);
        assert!(images.is_empty(), "the folder holds no image");
    }

    /// Once a folder read of the session did not answer in time, the listing before the first
    /// prompt is not started: there is no listing, and the read after the turns is `unreadable`.
    #[tokio::test]
    async fn after_a_late_read_the_folder_is_not_listed_and_reads_unreadable() {
        let home = tempfile::tempdir().expect("a home");
        let mut walks = Walks::new(Duration::from_millis(20));
        let release = stall(&mut walks, Reach::Folder).await;
        let mut watch = watch(home.path());
        watch.list(&mut walks).await;
        assert!(watch.before.is_none(), "not listed");
        let (read, images) = watch.read(&mut walks, true, Vec::new(), Vec::new()).await;
        let unread = HarnessFolderRead::unread("antigravity", FolderReadState::Unreadable);
        assert_eq!(read, unread);
        assert!(images.is_empty(), "nothing read");
        drop(release);
    }

    /// Listed in time, then a folder read of the session did not answer in time: the read after
    /// the turns is not started, and is `unreadable`.
    #[tokio::test]
    async fn a_listed_folder_reads_unreadable_after_a_late_read() {
        let home = tempfile::tempdir().expect("a home");
        let mut walks = Walks::new(Duration::from_millis(20));
        let mut watch = watch(home.path());
        watch.list(&mut walks).await;
        assert!(watch.before.is_some(), "listed");
        let release = stall(&mut walks, Reach::Folder).await;
        let (read, images) = watch.read(&mut walks, true, Vec::new(), Vec::new()).await;
        let unread = HarnessFolderRead::unread("antigravity", FolderReadState::Unreadable);
        assert_eq!(read, unread);
        assert!(images.is_empty(), "nothing read");
        drop(release);
    }

    /// A turn that did not run reads nothing, whatever the reads of the session.
    #[tokio::test]
    async fn a_turn_not_run_reads_nothing() {
        let home = tempfile::tempdir().expect("a home");
        let mut walks = Walks::new(Duration::from_secs(30));
        let mut watch = watch(home.path());
        watch.list(&mut walks).await;
        let (read, _) = watch.read(&mut walks, false, Vec::new(), Vec::new()).await;
        let not_run = HarnessFolderRead::unread("antigravity", FolderReadState::TurnNotRun);
        assert_eq!(read, not_run);
    }
}
