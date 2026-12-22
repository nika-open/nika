// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether an extraction still has a caller.
//!
//! An extraction runs on a thread of its own, which nothing can end from outside. The caller
//! says how to know that it left ([`while_wanted`]), and the parses, the walks and the
//! conversion ask as they go.

use std::cell::RefCell;
use std::rc::Rc;

use nika_types::extract::ExtractMode;

use crate::ExtractError;

type Left = Rc<dyn Fn() -> bool>;

thread_local! {
    /// How the extraction running on this thread knows that its caller left.
    static LEFT: RefCell<Option<Left>> = const { RefCell::new(None) };
}

/// Run `work`, whose extractions stop soon after `left` says that nobody waits for them any
/// more: [`crate::extract`] and the page digest then return an error in place of a value cut
/// short. The one before is restored on return, as on unwind.
pub fn while_wanted<R>(left: impl Fn() -> bool + 'static, work: impl FnOnce() -> R) -> R {
    /// Puts the one before back.
    struct Restore(Option<Left>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            LEFT.with(|left| *left.borrow_mut() = before);
        }
    }
    let _restore = Restore(LEFT.with(|slot| slot.borrow_mut().replace(Rc::new(left))));
    work()
}

/// Whether the caller of the extraction running on this thread left.
pub(crate) fn asked() -> bool {
    LEFT.with(|left| left.borrow().clone())
        .is_some_and(|left| left())
}

/// What an extraction its caller left says; nobody reads it.
pub(crate) const REASON: &str = "stopped: nothing waits for this page any more";

/// `value`, unless its caller left before it was whole.
pub(crate) fn checked<T>(value: T, mode: ExtractMode) -> Result<T, ExtractError> {
    if asked() {
        return Err(ExtractError::Html {
            mode,
            reason: REASON.to_owned(),
        });
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value is kept while its caller waits, and refused as soon as it left.
    #[test]
    fn a_value_nobody_waits_for_is_refused() {
        let read = || checked(7, ExtractMode::Text).map_err(|refusal| refusal.to_string());
        assert_eq!(read(), Ok(7));
        assert_eq!(while_wanted(|| false, read), Ok(7));
        let left = while_wanted(|| true, read);
        assert!(left.is_err_and(|refusal| refusal.contains(REASON)));
        assert_eq!(read(), Ok(7));
    }
}
