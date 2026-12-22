// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one sentence of a file refusal: what was asked, how it gets there, which file does not
//! grant it, and what to do.
//!
//! The place a link leads to is the disk's word, so a cloned project's as much as the author's.
//! The sentence offers an entry only where that entry opens the place and nothing wider, says to
//! look at a link the project chose before anything is granted, and shows no character that a
//! terminal would hide or obey.

use std::fmt::Write as _;
use std::path::{Component, Path};

use crate::{PathLink, grant_spelling, lexically_normalize, names_state_folder};

/// What a refusal says a person can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Remedy<'a> {
    /// The entry of the place is added to each file that lacks it.
    Add,
    /// The entry of the place is written in place of the refused grant, in each of `files`, which
    /// hold it: a program's grant names the place itself. `by_its_place`: once it is replaced, no
    /// entry shows the program the way it was given, so it is given the place instead.
    Replace {
        /// The files that hold the refused grant, each with the grant as it writes it.
        files: &'a [(Option<&'a str>, &'a str)],
        /// Whether the program is then given the place, and not the way there.
        by_its_place: bool,
    },
    /// No entry opens the place, for this reason.
    Closed(&'a str),
}

/// A path a file tool was asked for, or a grant of a program, whose place some file does not
/// grant. A file is named as a person knows it; `None` is the workflow being run, which nothing
/// named.
#[derive(Debug, Clone, Copy)]
pub struct PathRefusal<'a> {
    /// The path as it was asked for, or the grant as its file writes it.
    pub asked: &'a str,
    /// The project root, its own links followed.
    pub root: &'a Path,
    /// The operator's home folder, its links followed, when the judge knows it.
    pub home: Option<&'a Path>,
    /// The place it leads to, every link followed, before the first wildcard.
    pub place: &'a Path,
    /// The pattern below that place; empty for one path.
    pub tail: &'a str,
    /// Each link on the way there, in order ([`crate::links_on`]).
    pub links: &'a [PathLink],
    /// The place is a link's own name, which a write replaces: what that link leads to.
    pub replaces: Option<&'a Path>,
    /// The place is a folder the path makes and climbs out of ([`crate::Landing::left`]).
    pub makes: bool,
    /// The grant list the entry belongs to (`permits.fs.read`).
    pub list: &'a str,
    /// The files that do not grant the place.
    pub lacking: &'a [Option<&'a str>],
    /// What a person can do about it.
    pub remedy: Remedy<'a>,
}

impl PathRefusal<'_> {
    /// The refusal, in words a person can act on.
    #[must_use]
    pub fn said(&self) -> String {
        if self.leaves_a_state_folder() {
            return format!(
                "{} · a state folder is a real folder, and no line opens it through a link: put a \
                 real file or folder in place of that link",
                self.way()
            );
        }
        format!("{} · {}", self.fact(), self.way_out())
    }

    /// Whether the words name a state folder and a link in it, or in its place, leads out: the
    /// law of the state folder refuses that path whatever is granted.
    fn leaves_a_state_folder(&self) -> bool {
        names_state_folder(self.asked)
            && !self.links.is_empty()
            && !names_state_folder(&self.place.to_string_lossy())
    }

    /// How the words get to the place, where they do not name it themselves; empty otherwise.
    fn way(&self) -> String {
        let asked = shown(self.asked);
        if self.makes {
            let place = self.spelled(self.place);
            return format!("`{asked}` makes the folder `{place}` on its way");
        }
        // A link that leads to nothing is the place itself: what comes before it leads there.
        let crossed = self.links.iter().rfind(|link| link.at != self.place);
        match (self.replaces, crossed) {
            (Some(leads), _) => {
                let leads = self.spelled(leads);
                format!("`{asked}` is a link to `{leads}`, and a write replaces the link itself")
            }
            (None, None) => String::new(),
            (None, Some(link)) => {
                let leads = self.spelled(&link.leads);
                // The words are that link's own name, whether a file or a whole folder is offered.
                let itself = self.tail.is_empty() || self.root.join(self.asked) == link.at;
                if itself && link.leads == self.place {
                    format!("`{asked}` is a link to `{leads}`")
                } else {
                    let at = self.spelled(&link.at);
                    format!("`{asked}` goes through the link `{at}`, which leads to `{leads}`")
                }
            }
        }
    }

    /// What was asked, how it gets to the place, and who does not grant it.
    fn fact(&self) -> String {
        let (asked, list, way) = (shown(self.asked), self.list, self.way());
        if matches!(self.remedy, Remedy::Replace { .. }) {
            let way = if way.is_empty() {
                format!("`{asked}` leads to `{}`", self.spelled(self.place))
            } else {
                way
            };
            return format!(
                "{way} · an entry of `{list}` names the place itself for a program, never a link \
                 on the way to it"
            );
        }
        let does = if self.lacking.len() > 1 { "do" } else { "does" };
        let holders = named(self.lacking);
        if way.is_empty() {
            return format!("{holders} {does} not grant `{asked}` in `{list}`");
        }
        let what = if self.replaces.is_some() {
            "that name"
        } else {
            "that place"
        };
        format!("{way} · {holders} {does} not grant {what} in `{list}`")
    }

    fn way_out(&self) -> String {
        if let Some(why) = self.closed() {
            return why;
        }
        let (list, entry) = (self.list, self.entry());
        let first = if self.is_chosen_by_a_link_out_of_the_project() {
            "a link of the project chose that place, outside the project: look at it first · "
        } else {
            ""
        };
        let add =
            |files: &[Option<&str>]| format!("add `\"{entry}\"` to `{list}` in {}", named(files));
        let Remedy::Replace {
            files,
            by_its_place,
        } = self.remedy
        else {
            return format!("{first}to allow it, {}", add(self.lacking));
        };
        let mut steps: Vec<String> = Vec::new();
        for (at, (_, written)) in files.iter().enumerate() {
            if files[..at].iter().any(|(_, before)| before == written) {
                continue;
            }
            let holders: Vec<Option<&str>> = (files.iter())
                .filter(|(_, other)| other == written)
                .map(|(file, _)| *file)
                .collect();
            steps.push(format!(
                "replace `\"{}\"` by `\"{entry}\"` in `{list}` of {}",
                shown(written),
                named(&holders)
            ));
        }
        let lacking: Vec<Option<&str>> = (self.lacking.iter())
            .filter(|lacks| !files.iter().any(|(file, _)| file == *lacks))
            .copied()
            .collect();
        if !lacking.is_empty() {
            steps.push(add(&lacking));
        }
        if by_its_place {
            steps.push("give the program that path".to_owned());
        }
        format!("{first}to allow it, {}", steps.join(" · "))
    }

    /// Why no entry is offered for the place: none opens it, none names it alone, or a person
    /// looks at the link before anything else.
    fn closed(&self) -> Option<String> {
        if let Remedy::Closed(why) = self.remedy {
            return Some(why.to_owned());
        }
        let place = self.place.to_str();
        if place.is_some_and(names_state_folder) {
            return Some(
                "a workflow reaches only its own folder there (`./.nika/state/<its name>/**`), \
                 and no other line opens it"
                    .to_owned(),
            );
        }
        if names_state_folder(self.asked) {
            return Some(format!(
                "it is spelled through a state folder, and no line opens it that way: name \
                 `{}` itself",
                self.spelled(self.place)
            ));
        }
        if (self.home).is_some_and(|home| lies_in_engine_folder(home, self.place)) {
            return Some("no line opens it: it lies in the engine's own folder".to_owned());
        }
        if let Some(keys) = self.keys_behind_a_link() {
            return Some(format!(
                "that place {keys}: look at the link first, for no line is offered for it"
            ));
        }
        if place.is_none_or(|place| place.contains("${{") || place.chars().any(misread)) {
            return Some(
                "no line can name it: a grant reads a character of that name another way, or \
                 nothing shows it · rename what the link or the path names first"
                    .to_owned(),
            );
        }
        None
    }

    /// The folder of keys a link leads into, or the home folder it opens whole.
    fn keys_behind_a_link(&self) -> Option<String> {
        if self.links.is_empty() {
            return None;
        }
        let folder = (self.place.components())
            .filter_map(|part| part.as_os_str().to_str())
            .find(|name| {
                KEY_FOLDERS
                    .iter()
                    .any(|keys| name.eq_ignore_ascii_case(keys))
            });
        if let Some(name) = folder {
            return Some(format!("is in `{}`, a folder of keys", shown(name)));
        }
        let whole_home =
            !self.tail.is_empty() && (self.home).is_some_and(|home| home.starts_with(self.place));
        whole_home.then(|| "holds the home folder, its folders of keys included".to_owned())
    }

    /// Whether the words stay in the project and a link in it leads out.
    fn is_chosen_by_a_link_out_of_the_project(&self) -> bool {
        !self.place.starts_with(self.root)
            && (self.links.iter()).any(|link| link.at.starts_with(self.root))
    }

    /// The entry that grants the place, with the pattern below it. An absolute path with no link on
    /// its way is granted by its own words, `/tmp` staying `/tmp` on macOS.
    fn entry(&self) -> String {
        let names_it = self.links.is_empty()
            && self.replaces.is_none()
            && !self.makes
            && self.asked.ends_with(self.tail);
        if names_it && self.asked.starts_with('/') {
            return lexically_normalize(self.asked);
        }
        if self.tail.is_empty() {
            grant_spelling(self.root, self.place)
        } else {
            grant_spelling(self.root, &self.place.join(self.tail))
        }
    }

    fn spelled(&self, place: &Path) -> String {
        shown(&grant_spelling(self.root, place))
    }
}

/// The refusal of `asked`, a path or a grant, where nothing says where it lands
/// ([`crate::landing`]): no entry is offered, for none names a place.
#[must_use]
pub fn undecided_path(asked: &str) -> String {
    format!(
        "`{}` leads nowhere anyone can say: the links on its way turn in a circle, or a folder \
         there lets nobody look into it · look at that path first, for no line is offered for it",
        shown(asked)
    )
}

/// The folders whose content opens other machines and accounts, by their name alone.
const KEY_FOLDERS: [&str; 4] = [".ssh", ".aws", ".gnupg", "Keychains"];

/// Whether `place` lies in `~/.nika`, in any letter case.
fn lies_in_engine_folder(home: &Path, place: &Path) -> bool {
    (place.strip_prefix(home).ok())
        .and_then(|below| match below.components().next() {
            Some(Component::Normal(name)) => name.to_str(),
            _ => None,
        })
        .is_some_and(|name| name.eq_ignore_ascii_case(".nika"))
}

/// The files, as a sentence names them.
fn named(files: &[Option<&str>]) -> String {
    let names: Vec<String> = (files.iter())
        .map(|file| {
            file.map_or("this workflow".to_owned(), |file| {
                format!("`{}`", shown(file))
            })
        })
        .collect();
    match names.split_last() {
        None => "this workflow".to_owned(),
        Some((only, [])) => only.clone(),
        Some((last, before)) => format!("{} and {last}", before.join(", ")),
    }
}

/// `text` as a sentence shows it: a character that ends the quote, or that a terminal hides or
/// obeys, is written by its number.
fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '`' || unseen(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether a grant that holds `c` would not name one place, or would not show the place it names.
fn misread(c: char) -> bool {
    matches!(c, '*' | '"' | '`') || (c == '\\' && !cfg!(windows)) || unseen(c)
}

/// A control character, or one that is not drawn or that turns the writing direction.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A refusal of `asked` under the project `/p`, by this workflow, that nothing led astray.
    fn refused<'a>(asked: &'a str, place: &'a str) -> PathRefusal<'a> {
        PathRefusal {
            asked,
            root: Path::new("/p"),
            home: Some(Path::new("/home/me")),
            place: Path::new(place),
            tail: "",
            links: &[],
            replaces: None,
            makes: false,
            list: "permits.fs.read",
            lacking: &[None],
            remedy: Remedy::Add,
        }
    }

    fn link(at: &str, leads: &str) -> [PathLink; 1] {
        [PathLink {
            at: PathBuf::from(at),
            leads: PathBuf::from(leads),
        }]
    }

    #[test]
    fn a_refusal_names_the_link_the_file_and_the_entry() {
        let said = PathRefusal {
            links: &link("/p/box/app", "/away/app"),
            lacking: &[Some("parent.nika")],
            ..refused("./box/app/config.json", "/away/app/config.json")
        };
        assert_eq!(
            said.said(),
            "`./box/app/config.json` goes through the link `./box/app`, which leads to \
             `/away/app` · `parent.nika` does not grant that place in `permits.fs.read` · a link \
             of the project chose that place, outside the project: look at it first · to allow \
             it, add `\"/away/app/config.json\"` to `permits.fs.read` in `parent.nika`"
        );
    }

    #[test]
    fn a_path_that_is_itself_a_link_is_said_to_be_one() {
        let said = PathRefusal {
            links: &link("/p/alias.txt", "/p/in.txt"),
            ..refused("./alias.txt", "/p/in.txt")
        };
        assert_eq!(
            said.said(),
            "`./alias.txt` is a link to `./in.txt` · this workflow does not grant that place in \
             `permits.fs.read` · to allow it, add `\"./in.txt\"` to `permits.fs.read` in this \
             workflow"
        );
    }

    #[test]
    fn a_refusal_without_a_link_names_no_link() {
        let said = PathRefusal {
            list: "permits.fs.write",
            lacking: &[Some("child.nika"), Some("parent.nika")],
            ..refused("./out/x.md", "/p/out/x.md")
        };
        assert_eq!(
            said.said(),
            "`child.nika` and `parent.nika` do not grant `./out/x.md` in `permits.fs.write` · \
             to allow it, add `\"./out/x.md\"` to `permits.fs.write` in `child.nika` and \
             `parent.nika`"
        );
        // An absolute path is granted as it is written.
        let said = refused("/tmp/a/./b", "/private/tmp/a/b").said();
        assert!(
            said.ends_with("add `\"/tmp/a/b\"` to `permits.fs.read` in this workflow"),
            "{said}"
        );
    }

    #[test]
    fn a_write_over_a_link_names_the_link_itself() {
        let said = PathRefusal {
            replaces: Some(Path::new("/p/data/v.json")),
            list: "permits.fs.write",
            ..refused("./out/chart.vl.json", "/p/out/chart.vl.json")
        };
        assert_eq!(
            said.said(),
            "`./out/chart.vl.json` is a link to `./data/v.json`, and a write replaces the link \
             itself · this workflow does not grant that name in `permits.fs.write` · to allow \
             it, add `\"./out/chart.vl.json\"` to `permits.fs.write` in this workflow"
        );
    }

    #[test]
    fn a_grant_a_program_cannot_use_is_replaced_in_each_file_that_holds_it() {
        let holders = [
            (Some("child.nika"), "./build/**"),
            (Some("parent.nika"), "./build/**"),
        ];
        let said = |files: &[(Option<&str>, &str)], by_its_place: bool| {
            PathRefusal {
                links: &link("/p/build", "/p/dist"),
                tail: "**",
                list: "permits.fs.write",
                lacking: &[Some("parent.nika"), Some("root.nika")],
                remedy: Remedy::Replace {
                    files,
                    by_its_place,
                },
                ..refused("./build/**", "/p/dist")
            }
            .said()
        };
        let replaced = "`./build/**` goes through the link `./build`, which leads to `./dist` · an entry of \
             `permits.fs.write` names the place itself for a program, never a link on the way to \
             it · to allow it, replace `\"./build/**\"` by `\"./dist/**\"` in `permits.fs.write` \
             of `child.nika` and `parent.nika` · add `\"./dist/**\"` to `permits.fs.write` in \
             `root.nika`";
        assert_eq!(said(&holders, false), replaced);
        assert_eq!(
            said(&holders, true),
            format!("{replaced} · give the program that path")
        );
        // Each file is told the entry it holds, as it writes it.
        let two = [holders[0], (Some("parent.nika"), "/p/build/**")];
        let said = said(&two, false);
        assert!(
            said.ends_with(
                "replace `\"./build/**\"` by `\"./dist/**\"` in `permits.fs.write` of \
                 `child.nika` · replace `\"/p/build/**\"` by `\"./dist/**\"` in \
                 `permits.fs.write` of `parent.nika` · add `\"./dist/**\"` to \
                 `permits.fs.write` in `root.nika`"
            ),
            "{said}"
        );
    }

    /// An entry is offered only where it opens the place and nothing else.
    #[test]
    fn no_entry_is_offered_for_a_place_none_opens_or_none_names() {
        let linked = link("/p/l", "/away");
        for (place, tail, links, says) in [
            (
                "/p/.nika/state/me/s.json",
                "",
                &[][..],
                "no other line opens it",
            ),
            (
                "/p/.nika/state/me",
                "**",
                &linked[..],
                "no other line opens it",
            ),
            (
                "/home/me/.nika/keys",
                "",
                &linked,
                "the engine's own folder",
            ),
            ("/home/me/.NIKA", "**", &linked, "the engine's own folder"),
            (
                "/home/me/.ssh/id_x",
                "",
                &linked,
                "`.ssh`, a folder of keys",
            ),
            ("/home/me/.AWS", "**", &linked, "`.AWS`, a folder of keys"),
            (
                "/home/me/Library/Keychains/x",
                "",
                &linked,
                "`Keychains`, a folder of keys",
            ),
            ("/home", "**", &linked, "holds the home folder"),
            ("/away/a*b", "", &linked, "no line can name it"),
            ("/p/a*b", "", &[], "no line can name it"),
            ("/away/${{ x }}", "", &linked, "no line can name it"),
        ] {
            let said = PathRefusal {
                tail,
                links,
                ..refused("./l/x", place)
            }
            .said();
            assert!(said.contains(says), "{place}: {said}");
            assert!(!said.contains("add `"), "{place}: {said}");
        }
        // The keys an author names in the file itself are the author's to grant.
        let said = refused("/home/me/.ssh/id_x", "/home/me/.ssh/id_x").said();
        assert!(said.contains("add `\"/home/me/.ssh/id_x\"`"), "{said}");
        // A file of the home folder, and a folder beside it.
        for (place, tail) in [("/home/me/notes.md", ""), ("/home/other", "**")] {
            let said = PathRefusal {
                tail,
                links: &linked,
                ..refused("./l/x", place)
            }
            .said();
            assert!(
                said.contains("look at it first") && said.contains("add `"),
                "{said}"
            );
        }
        let closed = PathRefusal {
            remedy: Remedy::Closed("no line opens it: a reason"),
            ..refused("./l/x", "/p/nika.yaml")
        };
        assert!(closed.said().ends_with(" · no line opens it: a reason"));
    }

    /// The own state folder is a real folder: a link in its place is said, with the folder it
    /// leads to, and no entry opens it, one that names that folder included.
    #[test]
    fn a_link_that_leads_out_of_a_state_folder_is_said_and_no_entry_is_offered() {
        let said = PathRefusal {
            links: &link("/p/.nika/state/one", "/away/app"),
            ..refused("./.nika/state/one/s.txt", "/away/app/s.txt")
        }
        .said();
        assert_eq!(
            said,
            "`./.nika/state/one/s.txt` goes through the link `./.nika/state/one`, which leads to \
             `/away/app` · a state folder is a real folder, and no line opens it through a link: \
             put a real file or folder in place of that link"
        );
    }

    /// Words that pass through a state folder and climb out of it open nothing, whatever the
    /// place: a grant of the place is reached by its own name.
    #[test]
    fn a_path_spelled_through_a_state_folder_is_told_the_place_to_name() {
        let said = refused("./.nika/state/one/../../../data/x", "/p/data/x").said();
        assert!(
            said.ends_with("no line opens it that way: name `./data/x` itself"),
            "{said}"
        );
        assert!(!said.contains("add `"), "{said}");
    }

    #[test]
    fn a_folder_a_path_makes_on_its_way_is_said() {
        let said = PathRefusal {
            links: &link("/p/box/app", "/away/app"),
            makes: true,
            list: "permits.fs.write",
            ..refused("./box/app/new/../../../p/x.txt", "/away/app/new")
        }
        .said();
        assert_eq!(
            said,
            "`./box/app/new/../../../p/x.txt` makes the folder `/away/app/new` on its way · this \
             workflow does not grant that place in `permits.fs.write` · a link of the project \
             chose that place, outside the project: look at it first · to allow it, add \
             `\"/away/app/new\"` to `permits.fs.write` in this workflow"
        );
    }

    #[test]
    fn a_path_that_lands_nowhere_is_said_and_no_entry_is_offered() {
        let said = undecided_path("./a`b");
        assert!(
            said.starts_with("`./a\\u{60}b` leads nowhere anyone can say"),
            "{said}"
        );
        assert!(!said.contains("add `"), "{said}");
    }

    #[test]
    fn a_name_is_shown_without_what_a_terminal_obeys() {
        let asked = "./a\u{1b}[2J\u{202e}`\n\u{200b}é.txt";
        let place = format!("/p/{}", &asked[2..]);
        let said = refused(asked, &place).said();
        assert!(
            said.contains("`./a\\u{1b}[2J\\u{202e}\\u{60}\\u{a}\\u{200b}é.txt`"),
            "{said}"
        );
        assert!(said.contains("no line can name it"), "{said}");
        assert!(!said.chars().any(unseen), "{said}");
    }
}
