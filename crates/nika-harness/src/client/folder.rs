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
//! The listing and the read are blocking file I/O, done off the runtime's threads. Every beat
//! is best effort, as every beat: a stream no one reads drops them.

use nika_kernel::ai::harness::{
    DeclaredImages, FolderReadState, HarnessError, HarnessEvent, HarnessFolderRead, HarnessOutcome,
    HarnessRequest, HarnessStopReason,
};
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;
use crate::session_folder::{Before, SessionFolder, plain_component};

/// A session whose folder is read after its turns.
pub(super) struct FolderWatch {
    folder: SessionFolder,
    declared: DeclaredImages,
    session_id: String,
    /// The listing just before the first prompt, once taken.
    before: Option<Before>,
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
        let Some(watch) = self.folder.as_mut() else {
            return;
        };
        let (folder, id) = (watch.folder.clone(), watch.session_id.clone());
        let listed = tokio::task::spawn_blocking(move || folder.before(&id)).await;
        // A listing that could not finish is no listing: the read after the turns refuses.
        watch.before = listed.ok();
    }

    /// Once the last turn ended and before the session closes: read the folder when every turn
    /// `ran`, and send what the read found, then each image it took.
    pub(super) async fn read_folder(&mut self, request: &HarnessRequest, ran: bool) {
        let Some(watch) = self.folder.take() else {
            return;
        };
        let seat = watch.folder.seat.clone();
        let (Some(before), true) = (watch.before, ran) else {
            let state = if ran {
                FolderReadState::Unreadable
            } else {
                FolderReadState::TurnNotRun
            };
            self.send_folder_read(HarnessFolderRead::unread(seat, state))
                .await;
            return;
        };
        let (delivered, prompt_images) = (self.media.images(), request.images.clone());
        let (folder, id, declared) = (watch.folder, watch.session_id, watch.declared);
        let read = tokio::task::spawn_blocking(move || {
            folder.read(&id, &before, declared, &delivered, &prompt_images)
        })
        .await;
        let Ok((read, images)) = read else {
            let unread = HarnessFolderRead::unread(seat, FolderReadState::Unreadable);
            self.send_folder_read(unread).await;
            return;
        };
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
