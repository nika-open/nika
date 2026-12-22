// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The washed capability shelf, compiled in.
//!
//! `data/shelf.tsv` is generated outside this repository (the catalogue factory) from cards that
//! passed a wash, a reviewer pass and, for the top tier, a dated probe or a sealed run. It is
//! read-only and carries no vendor code: one line per card, public fields only.
//!
//! The table is small enough to embed and large enough to be useful, so it is included as text and
//! split once, lazily. Nothing touches the filesystem and nothing allocates per lookup beyond the
//! first split.
//!
//! Columns: `id kind tier provider capabilities effects pricing licence title`. `effects` is one
//! letter-and-sign pair per role, in alphabetical order (`d- p- r+ s- w-`): `+` means yes, `-` no,
//! `?` unknown. The letter is there so a code read by eye cannot be mistaken.

use std::sync::OnceLock;

/// One shelf card, borrowed from the embedded table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShelfCard {
    id: &'static str,
    kind: &'static str,
    tier: &'static str,
    provider: &'static str,
    capabilities: &'static str,
    effects: &'static str,
    pricing: &'static str,
    licence: &'static str,
    title: &'static str,
}

impl ShelfCard {
    /// The card id, as the door returns it.
    #[must_use]
    pub fn id(&self) -> &'static str {
        self.id
    }
    /// `api`, `dataset` or `repository`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        self.kind
    }
    /// How far the card was checked: `probed` or `proven` in this table.
    #[must_use]
    pub fn tier(&self) -> &'static str {
        self.tier
    }
    /// Who publishes the thing.
    #[must_use]
    pub fn provider(&self) -> &'static str {
        self.provider
    }
    /// Comma-separated `object.action` names.
    #[must_use]
    pub fn capabilities(&self) -> &'static str {
        self.capabilities
    }
    /// The effect code, one letter-and-sign pair per role in alphabetical order.
    #[must_use]
    pub fn effects(&self) -> &'static str {
        self.effects
    }
    /// `priced`, `free` or `unpriced`.
    #[must_use]
    pub fn pricing(&self) -> &'static str {
        self.pricing
    }
    /// The SPDX id of the item, when one was declared.
    #[must_use]
    pub fn licence(&self) -> &'static str {
        self.licence
    }
    /// The title the publisher wrote, read as data.
    #[must_use]
    pub fn title(&self) -> &'static str {
        self.title
    }

    /// One role of the effect code: `Some(true)` yes, `Some(false)` no, `None` unknown or absent.
    #[must_use]
    pub fn effect(&self, role: crate::shelf::Role) -> Option<bool> {
        // A pair per role: the letter sits at 2n, its sign at 2n + 1.
        match self.effects.as_bytes().get(role as usize * 2 + 1) {
            Some(b'+') => Some(true),
            Some(b'-') => Some(false),
            _ => None,
        }
    }

    fn parse(line: &'static str) -> Option<Self> {
        let mut fields = line.split('\t');
        let card = Self {
            id: fields.next()?,
            kind: fields.next()?,
            tier: fields.next()?,
            provider: fields.next()?,
            capabilities: fields.next()?,
            effects: fields.next()?,
            pricing: fields.next()?,
            licence: fields.next()?,
            title: fields.next()?,
        };
        (!card.id.is_empty() && fields.next().is_none()).then_some(card)
    }
}

/// The five effect roles, in the order the effect code encodes them.
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Deletes = 0,
    Pays = 1,
    Reads = 2,
    Sends = 3,
    Writes = 4,
}

static RAW: &str = include_str!("../data/shelf.tsv");

fn table() -> &'static [ShelfCard] {
    static PARSED: OnceLock<Vec<ShelfCard>> = OnceLock::new();
    PARSED.get_or_init(|| {
        RAW.lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .filter_map(ShelfCard::parse)
            .collect()
    })
}

/// Every card on the shelf, in table order.
#[must_use]
pub fn all_shelf_cards() -> &'static [ShelfCard] {
    table()
}

/// One card by its exact id.
#[must_use]
pub fn find_shelf_card(id: &str) -> Option<ShelfCard> {
    table().iter().copied().find(|card| card.id == id)
}

/// Every card a provider publishes, by exact `provider_id`.
#[must_use]
pub fn shelf_cards_of(provider: &str) -> Vec<ShelfCard> {
    table()
        .iter()
        .copied()
        .filter(|card| card.provider == provider)
        .collect()
}

/// Every card carrying a capability, by exact `object.action`.
#[must_use]
pub fn shelf_cards_with(capability: &str) -> Vec<ShelfCard> {
    table()
        .iter()
        .copied()
        .filter(|card| {
            card.capabilities()
                .split(',')
                .any(|held| held == capability)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shelf_is_not_empty_and_every_line_parses() {
        assert!(all_shelf_cards().len() > 1000);
        assert_eq!(
            RAW.lines()
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .count(),
            all_shelf_cards().len(),
            "a line that does not parse would silently shrink the shelf"
        );
    }

    #[test]
    fn a_known_card_is_found_and_an_unknown_one_is_not() {
        let id = all_shelf_cards()[0].id();
        assert_eq!(find_shelf_card(id).map(|card| card.id()), Some(id));
        assert!(find_shelf_card("api.no-such-provider.example").is_none());
    }

    #[test]
    fn the_tier_is_earned_never_guessed() {
        for card in all_shelf_cards() {
            assert!(
                matches!(card.tier(), "probed" | "proven"),
                "{} carries {}",
                card.id(),
                card.tier()
            );
        }
    }

    #[test]
    fn the_effect_code_is_five_lettered_roles() {
        for card in all_shelf_cards() {
            assert_eq!(card.effects().len(), 10, "{}", card.id());
            assert!(
                card.effects().bytes().all(|byte| matches!(
                    byte,
                    b'd' | b'p' | b'r' | b's' | b'w' | b'+' | b'-' | b'?'
                ))
            );
        }
        // The code encodes roles in a fixed order: `d- p- r+ s- w-` reads as a read-only card,
        // and `?` as a role nobody measured.
        let read_only = all_shelf_cards()
            .iter()
            .find(|card| card.effects() == "d-p-r+s-w-")
            .expect("a read-only card on the shelf");
        assert_eq!(read_only.effect(Role::Reads), Some(true));
        assert_eq!(read_only.effect(Role::Writes), Some(false));
        assert_eq!(read_only.effect(Role::Deletes), Some(false));
        let unmeasured = all_shelf_cards()
            .iter()
            .find(|card| card.effects().starts_with("d?"))
            .expect("a card whose deletes nobody measured");
        assert_eq!(unmeasured.effect(Role::Deletes), None);
    }

    /// Each column is read into its own field and each effect sign at its own role. The shipped
    /// table is regenerated outside this repository, so the line is written here.
    #[test]
    fn a_line_is_read_column_by_column_and_role_by_role() {
        let card = ShelfCard::parse(
            "api.example\tapi\tproven\texample.org\tfile.get,file.put\td+p-r?s+w-\tpriced\tMIT\tAn example",
        )
        .expect("a nine-column line parses");
        assert_eq!(card.id(), "api.example");
        assert_eq!(card.kind(), "api");
        assert_eq!(card.tier(), "proven");
        assert_eq!(card.provider(), "example.org");
        assert_eq!(card.capabilities(), "file.get,file.put");
        assert_eq!(card.effects(), "d+p-r?s+w-");
        assert_eq!(card.pricing(), "priced");
        assert_eq!(card.licence(), "MIT");
        assert_eq!(card.title(), "An example");
        assert_eq!(card.effect(Role::Deletes), Some(true));
        assert_eq!(card.effect(Role::Pays), Some(false));
        assert_eq!(card.effect(Role::Reads), None);
        assert_eq!(card.effect(Role::Sends), Some(true));
        assert_eq!(card.effect(Role::Writes), Some(false));
    }

    /// A line with no id, a column short or a column over is no card.
    #[test]
    fn a_line_with_no_id_or_another_number_of_columns_is_refused() {
        assert!(ShelfCard::parse("id\tk\tt\tp\tc\te\tf\tl\ttitle").is_some());
        for line in [
            "\tk\tt\tp\tc\te\tf\tl\ttitle",
            "id\tk\tt\tp\tc\te\tf\tl",
            "id\tk\tt\tp\tc\te\tf\tl\ttitle\textra",
        ] {
            assert_eq!(ShelfCard::parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn cards_are_found_by_provider_and_by_capability() {
        let provider = all_shelf_cards()[0].provider();
        assert!(
            shelf_cards_of(provider)
                .iter()
                .all(|card| card.provider() == provider)
        );
        assert!(!shelf_cards_of(provider).is_empty());
        let capability = all_shelf_cards()[0]
            .capabilities()
            .split(',')
            .next()
            .unwrap();
        let holds = |card: &ShelfCard| {
            card.capabilities()
                .split(',')
                .any(|held| held == capability)
        };
        assert!(!shelf_cards_with(capability).is_empty());
        assert!(shelf_cards_with(capability).iter().all(holds));
        assert_eq!(
            shelf_cards_with(capability).len(),
            all_shelf_cards().iter().filter(|card| holds(card)).count()
        );
    }
}
