// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run's pictures on a terminal that draws them (#2164): a strip of thumbnails under the
//! card, and beside a `choice` question that chooses among images. The display crate builds the
//! strip; this module does the reads it refuses, and only on the terms below.
//!
//! - Only on the interactive surface of a terminal the CLI door found able to draw images
//!   (`Theme::pictures`); every sober register keeps its bytes. The card's strip is read and
//!   drawn only for a green run, after its seal.
//! - Only files the run, or a run it called, saved: the paths the fruit fold names (`nika:write`,
//!   the image builtins' own outputs, an agent task's saved images) in the run's journal and in
//!   each child journal the run cites ([`nika_dap::store::cited_children`]: a call's `child`
//!   row, a fan-out item's `child`) and that succeeded, from the same folder, breadth first (a
//!   failed attempt's journal is cited too, and is skipped by its verdict): at most [`RUNS`]
//!   journals and [`DEPTH`] levels, each journal read like an image (never a link, never a
//!   pipe) within [`JOURNAL_BYTES`] and the whole tree within [`TREE_BYTES`], spilled values
//!   never loaded. Never a path a seat reported, and no journal the run does not cite. What is
//!   drawn is what is at that path when it is read.
//! - Only a name ending in `.png`, `.jpg`, `.jpeg` or `.webp` is read, and the file itself is
//!   never a link nor anything but a regular file (opened with `O_NOFOLLOW | O_NONBLOCK`, the
//!   handle checked), within the byte caps counted on every read; it is drawn only when its
//!   header reads as an image the protocol takes.

use std::collections::{BTreeSet, VecDeque};
use std::io::{Read as _, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use nika_runtime::WorkflowPause;

use crate::Theme;
use crate::display::{fruit, picture, render};

/// The most pictures one strip shows.
const STRIP_PICTURES: usize = 4;
/// The largest file drawn, and the most bytes one strip reads.
const PICTURE_BYTES: u64 = 6 * 1024 * 1024;
const STRIP_BYTES: u64 = 16 * 1024 * 1024;
/// The most journals one run's tree reads (its own included), the largest one, the most bytes
/// of journal the whole tree reads, and how deep it follows calls.
const RUNS: usize = 32;
const JOURNAL_BYTES: u64 = 8 * 1024 * 1024;
const TREE_BYTES: u64 = 32 * 1024 * 1024;
const DEPTH: usize = 3;
/// How long the closing `ESC \` of a cut strip is retried on a terminal that is not ready.
const CLOSE_TRIES: u32 = 100;
const CLOSE_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);

/// The strip of the files a green run and the runs it called saved, built once the run is
/// sealed: `None` unless the terminal draws images, the run succeeded and one of those files is
/// an image the terminal takes. Read from its sealed journal `journal` and the child journals
/// that journal cites; without a journal, the run's own files only. Never in a `nika try`
/// rehearsal, whose room is gone when the verb returns.
pub(super) fn card_strip(
    view: &crate::RunView,
    theme: Theme,
    rehearsal: bool,
    journal: Option<&Path>,
) -> Option<String> {
    if theme.pictures.is_none() || view.verdict != Some(true) || rehearsal {
        return None;
    }
    // The run's own files first, from the fold in hand: they show even when its journal is past
    // the cap; then those of the runs it called.
    let mut saved = written(view);
    for path in journal.map(saved_in_tree).unwrap_or_default() {
        if !saved.contains(&path) {
            saved.push(path);
        }
    }
    let named: Vec<(String, String)> = (saved.into_iter())
        .map(|path| (name_of(&render::escape_controls(&path)), path))
        .collect();
    strip_of(&named, theme)
}

/// Write `strip` to `out`, ignoring a failure. A write cut inside an image sequence is closed
/// with `ESC \`, retried for a bounded time while the terminal is not ready, so the terminal
/// does not swallow what follows. `false` when the strip was not written whole.
pub(super) fn write_strip(out: &mut dyn Write, strip: &str) -> bool {
    if out
        .write_all(strip.as_bytes())
        .and_then(|()| out.flush())
        .is_ok()
    {
        return true;
    }
    for _ in 0..CLOSE_TRIES {
        match out.write_all(b"\x1b\\").and_then(|()| out.flush()) {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(CLOSE_PAUSE);
            }
            _ => break,
        }
    }
    false
}

/// The strip beside a `choice` question: each choice that names a file the paused run or a run
/// it called saved (from its journal `trace` and the child journals it cites), labelled by the
/// number the question lists it under. `None` when nothing can be drawn.
pub(super) fn choice_strip(pause: &WorkflowPause, trace: &Path, theme: Theme) -> Option<String> {
    theme.pictures?;
    // Another kind of question, or one among plain words, reads nothing.
    if pause.mode != "choice" || !pause.choices.iter().any(|choice| image_name(choice)) {
        return None;
    }
    strip_of(&choices_named(&pause.choices, &saved_in_tree(trace)), theme)
}

/// The choices that name a path in `saved`, each labelled with the number the question lists
/// it under and its file name (escaped).
fn choices_named(choices: &[String], saved: &[String]) -> Vec<(String, String)> {
    (choices.iter().enumerate())
        .filter(|(_, choice)| saved.iter().any(|path| path == *choice))
        .map(|(n, choice)| {
            let label = format!("{} · {}", n + 1, name_of(&render::escape_controls(choice)));
            (label, choice.clone())
        })
        .collect()
}

/// The last part of a printed path, as a label.
fn name_of(printed: &str) -> String {
    printed.rsplit('/').next().unwrap_or(printed).to_owned()
}

/// The paths the fruit fold names in `view`.
fn written(view: &crate::RunView) -> Vec<String> {
    (fruit::written(view).0.into_iter())
        .map(|file| file.path)
        .collect()
}

/// The paths the fruit fold names in the journal `root` and in each journal it cites as a
/// child run that succeeded, then theirs, breadth first, each journal read once and each path
/// kept once: at most [`RUNS`] journals and [`DEPTH`] levels below `root`, within
/// [`TREE_BYTES`] of journal. A child journal whose run did not succeed (an earlier failed
/// attempt is cited too) is skipped with the runs it called; `root` itself is read whatever its
/// verdict (a paused run has none yet).
fn saved_in_tree(root: &Path) -> Vec<String> {
    let dir = root.parent().unwrap_or_else(|| Path::new("."));
    let mut saved: Vec<String> = Vec::new();
    let mut read = BTreeSet::new();
    let mut left = TREE_BYTES;
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::from([(root.to_path_buf(), 0)]);
    while let Some((journal, depth)) = queue.pop_front() {
        if read.len() == RUNS || left == 0 || !read.insert(journal.clone()) {
            continue;
        }
        let Some(events) = journal_events(&journal, &mut left) else {
            continue;
        };
        let mut view = crate::RunView::new();
        for event in &events {
            view.apply(event);
        }
        if depth > 0 && view.verdict != Some(true) {
            continue;
        }
        for path in written(&view) {
            if !saved.contains(&path) {
                saved.push(path);
            }
        }
        if depth < DEPTH {
            let cited = nika_dap::store::cited_children(&events).into_iter();
            queue.extend(cited.map(|child| (dir.join(child.trace_id), depth + 1)));
        }
    }
    saved
}

/// The events of the journal `path`, read quietly (nothing is printed before the question)
/// and like an image: the file itself a regular file of at most [`JOURNAL_BYTES`] and `room`
/// bytes, opened never through a link and never blocked on a pipe, its spilled values never
/// loaded. What is read comes off `room`. `None` otherwise or when it does not parse.
fn journal_events(path: &Path, room: &mut u64) -> Option<Vec<nika_event::Event>> {
    let bytes = read_regular(path, JOURNAL_BYTES.min(*room))?;
    *room = room.saturating_sub(u64::try_from(bytes.len()).ok()?);
    let raw = String::from_utf8(bytes).ok()?;
    let recovered = nika_dap::recover::recover_events(&raw, "journal").ok()?;
    Some(recovered.events)
}

/// Whether `path` names an image file by its extension: the only names a strip reads.
fn image_name(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

/// The strip of `named` (label, path), within the caps; `None` when nothing is drawn. Every
/// byte read counts toward [`STRIP_BYTES`], drawn or not.
fn strip_of(named: &[(String, String)], theme: Theme) -> Option<String> {
    let protocol = theme.pictures?;
    let mut read: Vec<(&str, Vec<u8>, picture::Header)> = Vec::new();
    let mut total = 0_u64;
    for (label, path) in named {
        if read.len() == STRIP_PICTURES || total >= STRIP_BYTES {
            break;
        }
        if !image_name(path) {
            continue;
        }
        let Some(bytes) = read_capped(path, STRIP_BYTES - total) else {
            continue;
        };
        total += u64::try_from(bytes.len()).unwrap_or(STRIP_BYTES);
        let Some(header) = picture::header(&bytes) else {
            continue;
        };
        if picture::draws(protocol, header.format) {
            read.push((label.as_str(), bytes, header));
        }
    }
    let pictures: Vec<picture::Picture<'_>> = (read.iter())
        .map(|(label, bytes, header)| picture::Picture {
            label,
            bytes,
            header: *header,
        })
        .collect();
    let width = nika_tui::terminal::window_size().map_or(80, |(columns, _)| columns);
    let strip = picture::strip(&pictures, protocol, width, theme.ascii);
    (!strip.is_empty()).then_some(strip)
}

/// The bytes of `path` when the file itself is a regular file of at most `cap` bytes: opened
/// never through a link and never blocked on a pipe planted under the name, the handle
/// checked, read no further than that bound.
fn read_regular(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > cap {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes).ok()?;
    (u64::try_from(bytes.len()).ok()? <= cap).then_some(bytes)
}

/// The bytes of the image file `path`, within [`PICTURE_BYTES`] and `room`.
fn read_capped(path: &str, room: u64) -> Option<Vec<u8>> {
    read_regular(Path::new(path), PICTURE_BYTES.min(room))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes
    }

    fn room(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nika-pictures-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("room");
        dir
    }

    fn drawing() -> Theme {
        let mut theme = Theme::new(false, false, false);
        theme.pictures = Some(picture::Pictures::Kitty);
        theme
    }

    /// A sober theme reads nothing and draws nothing; a drawing one draws an image file, and
    /// never a link to one, a file that is not an image, one past the byte cap, a pipe, or a
    /// name that is not an image's.
    #[test]
    fn only_a_regular_image_file_within_the_caps_is_drawn() {
        let dir = room("caps");
        let image = dir.join("v1.png");
        std::fs::write(&image, png(1024, 1024)).expect("image");
        let text = dir.join("notes.png");
        std::fs::write(&text, "not an image").expect("text");
        let big = dir.join("big.png");
        let mut bytes = png(1024, 1024);
        bytes.resize(usize::try_from(PICTURE_BYTES).unwrap() + 1, 0);
        std::fs::write(&big, bytes).expect("big");
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(&image, &link).expect("link");
        let renamed = dir.join("v1.json");
        std::fs::write(&renamed, png(1024, 1024)).expect("an image under another name");
        let fifo = dir.join("pipe.png");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("fifo");
        let named = |path: &Path| vec![("1 · x".to_owned(), path.to_string_lossy().into_owned())];

        let sober = Theme::new(false, false, false);
        assert_eq!(strip_of(&named(&image), sober), None);
        let drawn = strip_of(&named(&image), drawing()).expect("an image is drawn");
        assert!(drawn.contains("\x1b_Ga=T,f=100,"), "{drawn:?}");
        for refused in [&text, &big, &link, &renamed, &fifo] {
            let strip = strip_of(&named(refused), drawing());
            assert_eq!(strip, None, "{}", refused.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A question draws the choices that name a file its run saved, labelled by the number it
    /// lists them under; a choice naming anything else is never read.
    #[test]
    fn a_question_draws_only_the_choices_its_run_saved() {
        let choices = ["./out/a.png", "./out/b.png", "./elsewhere/c.png", "none"].map(String::from);
        let saved = ["./out/b.png", "./out/a.png", "./out/sheet.png"].map(String::from);
        let named = choices_named(&choices, &saved);
        let named: Vec<(&str, &str)> = (named.iter())
            .map(|(label, path)| (label.as_str(), path.as_str()))
            .collect();
        assert_eq!(
            named,
            [("1 · a.png", "./out/a.png"), ("2 · b.png", "./out/b.png")]
        );
    }

    /// A journal, a child one included, is read only as a regular file within its cap and the
    /// tree's, never through a link and never from a pipe; one that cannot be read is skipped,
    /// and what was read comes off the tree's room.
    #[test]
    fn a_journal_that_is_a_link_a_pipe_or_too_large_is_skipped() {
        let dir = room("journals");
        let journal = dir.join("run.ndjson");
        let event = crate::display::demo::bare_event(nika_event::EventKind::TaskStarted, 0);
        let line = format!(
            "{}\n",
            serde_json::to_string(&event).expect("an event line")
        );
        std::fs::write(&journal, &line).expect("a one-event journal");
        let mut tree = TREE_BYTES;
        let events = journal_events(&journal, &mut tree).expect("a regular journal is read");
        assert_eq!(events.len(), 1);
        let line_bytes = u64::try_from(line.len()).unwrap();
        assert_eq!(
            tree,
            TREE_BYTES - line_bytes,
            "what was read comes off the room"
        );
        let alias = dir.join("link.ndjson");
        std::os::unix::fs::symlink(&journal, &alias).expect("link");
        let fifo = dir.join("pipe.ndjson");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("fifo");
        let large = dir.join("large.ndjson");
        let size = usize::try_from(JOURNAL_BYTES).unwrap() + 1;
        std::fs::write(&large, " ".repeat(size)).expect("a journal past the cap");
        for skipped in [&alias, &fifo, &large, &dir.join("missing.ndjson")] {
            let mut room = TREE_BYTES;
            assert!(
                journal_events(skipped, &mut room).is_none(),
                "{}",
                skipped.display()
            );
            assert_eq!(room, TREE_BYTES, "nothing read from {}", skipped.display());
        }
        let small = dir.join("small.ndjson");
        std::fs::write(&small, "\n\n").expect("two blank lines");
        let mut nearly_full = 1;
        assert!(
            journal_events(&small, &mut nearly_full).is_none(),
            "past the tree's room"
        );
        assert!(saved_in_tree(&dir.join("missing.ndjson")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The tree reads the root's files, then those of each child run the root cites that
    /// succeeded; a cited child whose run failed (an earlier attempt) adds nothing.
    #[test]
    fn the_tree_reads_the_files_of_each_child_run_that_succeeded() {
        use nika_event::EventKind;
        use nika_types::resource::{KeyValue, Value};
        let event = |kind, ms, fields: &[(&str, String)]| {
            let mut event = crate::display::demo::bare_event(kind, ms);
            for (key, value) in fields {
                event = event.with_field(KeyValue::new(*key, Value::String(value.clone())));
            }
            serde_json::to_string(&event).expect("an event line")
        };
        let task = |id: &str| ("task", id.to_owned());
        let child_row = |trace: &str| ("child", serde_json::json!({"trace_id": trace}).to_string());
        let drawn = |id: &str, path: &str, end| {
            let output = serde_json::json!({"path": path}).to_string();
            [
                event(
                    EventKind::TaskStarted,
                    0,
                    &[task(id), ("note", "invoke · nika:image_compose".to_owned())],
                ),
                event(EventKind::TaskCompleted, 1, &[task(id), ("output", output)]),
                event(end, 2, &[]),
            ]
            .join("\n")
        };
        let dir = room("tree");
        std::fs::write(
            dir.join("good.ndjson"),
            drawn("sheet", "out/v1.png", EventKind::WorkflowCompleted),
        )
        .expect("a green child");
        std::fs::write(
            dir.join("failed.ndjson"),
            drawn("sheet", "out/lost.png", EventKind::WorkflowFailed),
        )
        .expect("a failed attempt");
        let root = [
            event(
                EventKind::TaskStarted,
                0,
                &[task("own"), ("note", "invoke · nika:image_fx".to_owned())],
            ),
            event(
                EventKind::TaskCompleted,
                1,
                &[
                    task("own"),
                    (
                        "output",
                        serde_json::json!({"path": "out/own.png"}).to_string(),
                    ),
                ],
            ),
            event(
                EventKind::TaskStarted,
                2,
                &[
                    task("draw"),
                    ("note", "invoke · workflow:./draw.nika".to_owned()),
                ],
            ),
            event(
                EventKind::TaskCompleted,
                3,
                &[task("draw"), child_row("failed.ndjson")],
            ),
            event(
                EventKind::TaskStarted,
                4,
                &[
                    task("again"),
                    ("note", "invoke · workflow:./draw.nika".to_owned()),
                ],
            ),
            event(
                EventKind::TaskCompleted,
                5,
                &[task("again"), child_row("good.ndjson")],
            ),
        ]
        .join("\n");
        let parent = dir.join("parent.ndjson");
        std::fs::write(&parent, root).expect("a paused parent");
        assert_eq!(saved_in_tree(&parent), ["out/own.png", "out/v1.png"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `choice` question draws the image its run saved; the same pause of another kind draws
    /// nothing.
    #[test]
    fn only_a_choice_question_draws_its_choices() {
        use nika_event::EventKind;
        use nika_types::resource::{KeyValue, Value};
        let dir = room("kinds");
        let image = dir.join("v1.png").to_string_lossy().into_owned();
        std::fs::write(&image, png(64, 64)).expect("image");
        let line = |kind, ms, key: &str, value: String| {
            let event = crate::display::demo::bare_event(kind, ms)
                .with_field(KeyValue::new("task", Value::String("draw".to_owned())))
                .with_field(KeyValue::new(key, Value::String(value)));
            serde_json::to_string(&event).expect("an event line")
        };
        let output = serde_json::json!({"path": image.as_str()}).to_string();
        let note = "invoke · nika:image_fx".to_owned();
        let journal = dir.join("run.ndjson");
        let lines = [
            line(EventKind::TaskStarted, 0, "note", note),
            line(EventKind::TaskCompleted, 1, "output", output),
        ];
        std::fs::write(&journal, lines.join("\n")).expect("a paused run");
        let strip = |mode: &str| {
            let choices = vec![image.clone()];
            let pause = WorkflowPause::new("pick".into(), mode.into(), None, choices);
            choice_strip(&pause, &journal, drawing())
        };
        assert!(strip("choice").is_some_and(|drawn| drawn.contains("1 · v1.png")));
        assert_eq!(strip("confirm"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A question among plain words reads nothing, its journal included.
    #[test]
    fn a_question_among_plain_words_reads_nothing() {
        let journal = Path::new("/nowhere/never-read.ndjson");
        let choices = ["yes", "no"].map(String::from).to_vec();
        let pause = WorkflowPause::new("pick".into(), "choice".into(), None, choices);
        assert_eq!(choice_strip(&pause, journal, drawing()), None);
        assert!(image_name("./out/A.JPEG") && image_name("x.webp") && !image_name("x.json"));
    }

    /// A strip that cannot be written closes the sequence it was cut in, waiting while the
    /// terminal refuses the close for a while.
    #[test]
    fn a_cut_strip_closes_its_sequence_once_the_terminal_takes_it() {
        struct Busy {
            taken: Vec<u8>,
            refused_closes: u32,
        }
        impl Write for Busy {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if buf.starts_with(b"\x1b_G") {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                if self.refused_closes > 0 {
                    self.refused_closes -= 1;
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                self.taken.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Busy {
            taken: Vec::new(),
            refused_closes: 3,
        };
        assert!(!write_strip(&mut out, "\x1b_Ga=T;AAAA\x1b\\"));
        assert_eq!(out.taken, b"\x1b\\", "closed once the terminal took it");
        let mut fine = Vec::new();
        assert!(write_strip(&mut fine, "drawn"));
        assert_eq!(fine, b"drawn");
    }
}
