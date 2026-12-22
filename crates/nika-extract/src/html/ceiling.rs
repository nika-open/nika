// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the Markdown of a page may weigh.
//!
//! Markdown marks and indents the lines of a block and pads the cells of a table, so it is capped
//! against the size of the page. The cap is read after every element converted: past it, the
//! conversion ends there and is refused ([`Ceiling::judge`]), never cut.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use htmd::Element;
use htmd::element_handler::{HandlerResult, Handlers};
use nika_types::extract::ExtractMode;

use crate::{ExtractError, stop};

/// Bytes of Markdown for one byte of the page, and beyond that.
const TIMES: usize = 8;
const SPARE: usize = 1024 * 1024;

/// How many times the conversion may write as much as the ceiling, an element written once in
/// each element around it, and what one element counts for beside its bytes.
const PASSES: usize = 64;
const ELEMENT: usize = 256;

/// Bytes the padding of the page's tables may take, for one byte of the page and beyond that.
const PADDING_TIMES: usize = 4;
const SPARE_PADDING: usize = 512 * 1024;

/// The elements htmd converts by a handler of its own and that hold others. `span` keeps htmd's
/// shorter way, and so does an element htmd does not name: neither adds to what it holds.
pub(super) const CONVERTED: &[&str] = &[
    "a",
    "address",
    "article",
    "aside",
    "b",
    "blockquote",
    "body",
    "caption",
    "center",
    "code",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "html",
    "i",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "optgroup",
    "option",
    "p",
    "pre",
    "search",
    "section",
    "strong",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// The cap of one conversion, and what is left of its work.
pub(super) struct Ceiling {
    /// Bytes of the page.
    page: usize,
    /// Bytes its Markdown may take.
    bytes: usize,
    /// Bytes its tables may still pad their columns with.
    padding: AtomicUsize,
    work: AtomicUsize,
    past: AtomicBool,
}

impl Ceiling {
    pub(super) fn of(page: usize) -> Arc<Self> {
        let bytes = page * TIMES + SPARE;
        Arc::new(Self {
            page,
            bytes,
            padding: AtomicUsize::new(page * PADDING_TIMES + SPARE_PADDING),
            work: AtomicUsize::new(bytes * PASSES),
            past: AtomicBool::new(false),
        })
    }

    /// Whether the conversion is over: past the ceiling, or nobody waits for it.
    fn over(&self) -> bool {
        self.past.load(Ordering::Relaxed) || stop::asked()
    }

    /// Count the Markdown of one element.
    fn admits(&self, bytes: usize) -> bool {
        let within = bytes <= self.bytes && take(&self.work, bytes + ELEMENT);
        if !within {
            self.past.store(true, Ordering::Relaxed);
        }
        within
    }

    /// Whether a table may pad its columns with that many bytes.
    pub(super) fn pads(&self, bytes: usize) -> bool {
        take(&self.padding, bytes)
    }

    /// The Markdown of the page, refused past the ceiling.
    pub(super) fn judge(
        &self,
        markdown: String,
        mode: ExtractMode,
    ) -> Result<String, ExtractError> {
        let reason = if stop::asked() {
            stop::REASON.to_owned()
        } else if self.past.load(Ordering::Relaxed) || markdown.len() > self.bytes {
            format!(
                "its Markdown passes {} bytes, the most {} bytes of HTML may give ({TIMES} times \
                 its size and 1 MiB): read it with `mode: text`, or a part of it with \
                 `mode: selector`",
                self.bytes, self.page
            )
        } else {
            return Ok(markdown);
        };
        Err(ExtractError::Html { mode, reason })
    }
}

/// Take `bytes` of what is `left`, or nothing when that is less.
fn take(left: &AtomicUsize, bytes: usize) -> bool {
    left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
        left.checked_sub(bytes)
    })
    .is_ok()
}

/// The htmd handler that counts what the handlers before it write.
pub(super) fn counting(
    ceiling: Arc<Ceiling>,
) -> impl Fn(&dyn Handlers, Element<'_>) -> Option<HandlerResult> + Send + Sync + 'static {
    move |handlers, element| {
        if ceiling.over() {
            return None;
        }
        let read = handlers.fallback(element)?;
        ceiling.admits(read.content.len()).then_some(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ceiling holds for one element and for the whole: at it they pass, a byte past it they
    /// do not, and the conversion is over.
    #[test]
    fn a_byte_past_the_ceiling_is_past_it() {
        let ceiling = Ceiling::of(100);
        let most = 100 * TIMES + SPARE;
        let whole = |bytes: usize| ceiling.judge("x".repeat(bytes), ExtractMode::Markdown);
        assert!(whole(most).is_ok_and(|read| read.len() == most));
        assert!(whole(most + 1).is_err_and(|refusal| refusal.to_string().contains("mode: text")));
        assert!(ceiling.admits(most) && !ceiling.over());
        assert!(!ceiling.admits(most + 1) && ceiling.over());
        assert!(whole(1).is_err());
    }
}
