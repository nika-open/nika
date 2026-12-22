// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What stopped a draft the turn asked to propose, said as it happened: the check is named only
//! when it refused the draft (live test, 2026-12-21: thirty-seven minutes and three drafts that
//! passed it ended on « the check refused the draft »).

/// What stopped the draft whose proposal was refused last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// The choices it came with.
    Choices,
    /// The schedule it came with.
    Schedule,
    /// Something read before its check: no draft at all, what it dropped of the request, or
    /// where it lands.
    Unchecked,
    /// Its own check.
    Check,
    /// Its check is clean, and its verification did not come to an end.
    Unverified,
    /// Its check is clean, and its verification did not confirm it: the file that keeps its exact
    /// bytes, outside the project, when one does.
    Unconfirmed(Option<String>),
}

impl Held {
    /// What stopped it, and where a draft whose check is clean is, said in French when `french`;
    /// beside a proposal that still `waits`, it is the new one.
    pub(super) fn said(&self, waits: bool, french: bool) -> (String, Option<String>) {
        let new = match (waits, french) {
            (true, true) => "nouveau ",
            (true, false) => "new ",
            (false, _) => "",
        };
        let passes = |but: &str| {
            if french {
                format!(
                    "le {new}brouillon passe `nika check`, mais Nika n'a pas pu {but} qu'il fait ce que vous avez demandé"
                )
            } else {
                format!(
                    "the {new}draft passes `nika check`, but Nika could not {but} that it does what you asked"
                )
            }
        };
        let why = match (self, french) {
            (Self::Choices, true) => {
                "Nika a refusé les choix joints au brouillon, avant de le vérifier".to_owned()
            }
            (Self::Choices, false) => {
                "Nika refused the choices the draft came with, before checking it".to_owned()
            }
            (Self::Schedule, true) => {
                "Nika a refusé l'horaire joint au brouillon, avant de le vérifier".to_owned()
            }
            (Self::Schedule, false) => {
                "Nika refused the schedule the draft came with, before checking it".to_owned()
            }
            (Self::Unchecked, true) => {
                "aucun brouillon n'est arrivé jusqu'à la vérification de Nika".to_owned()
            }
            (Self::Unchecked, false) => "no draft reached Nika's check".to_owned(),
            (Self::Check, true) if waits => {
                "la vérification de Nika a refusé la révision".to_owned()
            }
            (Self::Check, true) => "la vérification de Nika a refusé le brouillon".to_owned(),
            (Self::Check, false) if waits => "Nika's check refused the revision".to_owned(),
            (Self::Check, false) => "Nika's check refused the draft".to_owned(),
            (Self::Unverified, true) => passes("finir de vérifier"),
            (Self::Unverified, false) => passes("finish verifying"),
            (Self::Unconfirmed(_), true) => passes("confirmer"),
            (Self::Unconfirmed(_), false) => passes("confirm"),
        };
        let kept = match (self, french) {
            (Self::Unconfirmed(Some(file)), true) => {
                format!("Le {new}brouillon est gardé dans `{file}`, hors de votre projet.")
            }
            (Self::Unconfirmed(Some(file)), false) => {
                format!("The {new}draft is kept as `{file}`, outside your project.")
            }
            (Self::Unverified | Self::Unconfirmed(None), true) => {
                format!("Le {new}brouillon reste dans cette conversation.")
            }
            (Self::Unverified | Self::Unconfirmed(None), false) => {
                format!("The {new}draft stays in this conversation.")
            }
            _ => return (why, None),
        };
        (why, Some(kept))
    }
}
