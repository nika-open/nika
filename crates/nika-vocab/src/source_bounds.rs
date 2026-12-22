// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bounds every YAML text the engine loads passes first: a workflow,
//! the project file, a skill's frontmatter. One door, so no reader loads a
//! text that another reader would refuse.
//!
//! The loader (marked-yaml over yaml-rust2's `Parser::load`) allocates the
//! whole node tree and recurses one frame per nesting level, so every
//! bound holds BEFORE it runs:
//! - the size of the source (memory);
//! - each line's indentation and its leading run of compact block
//!   indicators, cheap and named by their line;
//! - the nesting of the whole document, read from the reader's own event
//!   stream, which is a state machine and never recurses.

use std::fmt;

use yaml_rust2::Event;
use yaml_rust2::parser::Parser;

/// Maximum source size — 4 MiB. marked-yaml allocates the whole node
/// tree up-front, so this bounds load-time memory. A hand-written
/// workflow (even with inline JSON Schemas and long prompts), a project
/// file or a skill's frontmatter is kilobytes; 4 MiB is a memory-safety
/// bound, not a policy limit — far above any real file, loud below the
/// `u32::MAX` span ceiling (which stays a separate span-correctness guard).
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum nesting of a whole document: every mapping and sequence the
/// reader opens, block or flow, counted across lines. A real workflow
/// nests a few dozen levels; its values stop at 128 further on. 256 keeps
/// the loader's recursion inside the smallest stack a reader runs on: the
/// 1 MiB of the wasm build, half the 2 MiB of a spawned thread (a test
/// loads a document at the bound on 1 MiB).
pub const MAX_DOCUMENT_DEPTH: usize = 256;

/// Maximum leading-space indentation accepted per line — generous for
/// real files (block-scalar CONTENT with >1 KB of leading spaces is not a
/// workflow). The document bound holds the nesting itself; this one
/// refuses the line early and names it.
pub const MAX_INDENT_BYTES: usize = 1024;

/// Maximum COMPACT block nesting per line: the leading run of block
/// indicators (`- ` a sequence entry, `? ` an explicit key, `: ` its
/// value) opens one YAML level EACH with ZERO leading spaces, so the
/// indent bound never counts them. A real workflow never chains these
/// indicators on one line. No line opens more levels than a document may
/// hold, so the run stops at the document bound; this one refuses the
/// line early and names its form.
pub const MAX_COMPACT_BLOCK_RUN: usize = MAX_DOCUMENT_DEPTH;

/// A source past one of the bounds: the refusal, loud, with the line it
/// names when it names one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundBreach {
    message: String,
    line: Option<usize>,
}

impl BoundBreach {
    /// The refusal as one sentence (the reader's error carries it as is).
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The 1-based line the refusal names, when it names one.
    #[must_use]
    pub const fn line(&self) -> Option<usize> {
        self.line
    }
}

impl fmt::Display for BoundBreach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BoundBreach {}

/// Judge `source` against every bound, in the order that costs least
/// first: its size, then each line, then the whole document's nesting.
///
/// # Errors
/// A [`BoundBreach`] naming the bound and, for a line or a nesting, its
/// line.
pub fn check(source: &str) -> Result<(), BoundBreach> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(BoundBreach {
            message: format!(
                "the source is {} bytes (max {MAX_SOURCE_BYTES}) — rejected \
                 (memory-safety bound)",
                source.len()
            ),
            line: None,
        });
    }
    for (line_no, (_, line)) in lines(source).enumerate() {
        check_line(line_no + 1, line)?;
    }
    check_document_depth(source)
}

/// The source's lines, each with the byte offset where it starts and
/// without its break, split where yaml-rust2 breaks a line: `\r\n` once,
/// a lone `\r`, a `\n`. The bounds judge these lines, so they judge the
/// lines the reader scans.
pub fn lines(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut rest = Some((0_usize, source));
    std::iter::from_fn(move || {
        let (start, text) = rest?;
        if let Some(at) = text.find(['\r', '\n']) {
            let skip = if text[at..].starts_with("\r\n") { 2 } else { 1 };
            rest = Some((start + at + skip, &text[at + skip..]));
            Some((start, &text[..at]))
        } else {
            rest = None;
            Some((start, text))
        }
    })
}

/// The two per-line bounds of 1-based line `line_no`.
fn check_line(line_no: usize, line: &str) -> Result<(), BoundBreach> {
    let indent = line.bytes().take_while(|&b| b == b' ').count();
    if indent > MAX_INDENT_BYTES {
        return Err(BoundBreach {
            message: format!(
                "line {line_no} is indented {indent} spaces (max {MAX_INDENT_BYTES}) — \
                 nesting this deep is rejected (stack-safety bound)"
            ),
            line: Some(line_no),
        });
    }
    let levels = compact_block_run(&line[indent..]);
    if levels > MAX_COMPACT_BLOCK_RUN {
        return Err(BoundBreach {
            message: format!(
                "line {line_no} opens {levels} compact block levels (`- `, `? ` or \
                 `: `, max {MAX_COMPACT_BLOCK_RUN}) — nesting this deep is \
                 rejected (stack-safety bound)"
            ),
            line: Some(line_no),
        });
    }
    Ok(())
}

/// Count the leading run of compact block indicators — `- `, `? ` or
/// `: ` (the indicator + at least one space or tab) repeated, in any
/// mix, after any leading spaces and tabs. Each opens at most one
/// nesting level in YAML's compact form, so the count is an upper bound;
/// an indicator at EOL opens a level too, so it counts as the final one.
/// An indicator glued to text (`-1`, `?x`, `:x`) is a plain scalar and
/// ends the run.
fn compact_block_run(rest: &str) -> usize {
    let blank = |b: &u8| matches!(b, b' ' | b'\t');
    let mut n = 0;
    let mut b = rest.trim_start_matches([' ', '\t']).as_bytes();
    loop {
        if !matches!(b.first(), Some(b'-' | b'?' | b':')) {
            return n;
        }
        match b.get(1) {
            Some(next) if blank(next) => {
                n += 1;
                // skip the indicator + all following blanks to the next one
                b = &b[1..];
                while b.first().is_some_and(blank) {
                    b = &b[1..];
                }
            }
            // An indicator at end of line — the last level.
            None => return n + 1,
            _ => return n,
        }
    }
}

/// The nesting of the document, from the reader's event stream: each
/// mapping or sequence start opens a level and its end closes it. The walk
/// stops at the first level past the bound, or where the first document
/// ends, since the loader reads that one only. A scan error ends it with
/// no refusal: the loader meets the same error at the same event and
/// names it in its own words.
fn check_document_depth(source: &str) -> Result<(), BoundBreach> {
    let mut parser = Parser::new_from_str(source);
    let mut depth = 0_usize;
    loop {
        let Ok((event, mark)) = parser.next_token() else {
            return Ok(());
        };
        match event {
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                depth += 1;
                if depth > MAX_DOCUMENT_DEPTH {
                    let line = mark.line();
                    return Err(BoundBreach {
                        message: format!(
                            "line {line} nests {depth} levels deep (max \
                             {MAX_DOCUMENT_DEPTH}) — nesting this deep is \
                             rejected (stack-safety bound)"
                        ),
                        line: Some(line),
                    });
                }
            }
            Event::SequenceEnd | Event::MappingEnd => depth = depth.saturating_sub(1),
            Event::DocumentEnd | Event::StreamEnd => return Ok(()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
