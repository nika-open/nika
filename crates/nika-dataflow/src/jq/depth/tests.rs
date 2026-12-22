// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The measure held against jaq's own reader and writer: on texts the reader reads, it counts
//! the levels the read value nests and, after each byte, the brackets still open; the bounded
//! `fromjson` streams as jaq's own does; a value at the bound is written, and one level more is
//! refused, emitted or inside an error.

use jaq_core::load::{Arena, File, Loader};
use jaq_core::{Compiler, Vars};
use jaq_json::read;
use proptest::prelude::*;

use super::super::guarded;
use super::*;

/// A value of jaq's JSON superset: a written leaf (a number, `null`, a text or byte string,
/// escapes included), or an array or an object whose keys are values too.
#[derive(Debug, Clone)]
enum Tree {
    Leaf(String),
    Arr(Vec<Tree>),
    Obj(Vec<(Tree, Tree)>),
}

impl Tree {
    fn depth(&self) -> usize {
        match self {
            Self::Leaf(_) => 0,
            Self::Arr(items) => 1 + items.iter().map(Self::depth).max().unwrap_or(0),
            Self::Obj(entries) => {
                let parts = entries.iter().flat_map(|(key, item)| [key, item]);
                1 + parts.map(Self::depth).max().unwrap_or(0)
            }
        }
    }

    /// Write this value onto `text`, `gap` between its tokens (spaces, or a comment that holds
    /// brackets and quotes), and onto `open` the brackets open after each byte written.
    fn write(&self, text: &mut Vec<u8>, open: &mut Vec<usize>, gap: &[u8], depth: usize) {
        fn push(text: &mut Vec<u8>, open: &mut Vec<usize>, bytes: &[u8], after: usize) {
            text.extend_from_slice(bytes);
            open.extend(std::iter::repeat_n(after, bytes.len()));
        }
        let inside = depth + 1;
        match self {
            Self::Leaf(leaf) => push(text, open, leaf.as_bytes(), depth),
            Self::Arr(items) => {
                push(text, open, b"[", inside);
                for (at, item) in items.iter().enumerate() {
                    push(text, open, if at == 0 { gap } else { b"," }, inside);
                    item.write(text, open, gap, inside);
                }
                push(text, open, gap, inside);
                push(text, open, b"]", depth);
            }
            Self::Obj(entries) => {
                push(text, open, b"{", inside);
                for (at, (key, item)) in entries.iter().enumerate() {
                    push(text, open, if at == 0 { gap } else { b"," }, inside);
                    key.write(text, open, gap, inside);
                    push(text, open, gap, inside);
                    push(text, open, b":", inside);
                    item.write(text, open, gap, inside);
                }
                push(text, open, gap, inside);
                push(text, open, b"}", depth);
            }
        }
    }
}

/// How deep jaq's own read value nests, by recursion: the oracle, on values a test keeps small.
fn val_depth(value: &Val) -> usize {
    match value {
        Val::Arr(items) => 1 + items.iter().map(val_depth).max().unwrap_or(0),
        Val::Obj(entries) => {
            let parts = entries.iter().flat_map(|(key, item)| [key, item]);
            1 + parts.map(val_depth).max().unwrap_or(0)
        }
        _ => 0,
    }
}

/// The characters a string is drawn from: every one the measure reads, an escape serde writes
/// as `\u0001`, and two letters.
const TRICKY: &[char] = &['[', ']', '{', '}', '"', '\\', '#', '\n', '\u{1}', 'a', 'é'];

fn text_string() -> impl Strategy<Value = String> {
    proptest::collection::vec(proptest::sample::select(TRICKY), 0..6).prop_map(|chars| {
        let text: String = chars.into_iter().collect();
        serde_json::to_string(&text).unwrap_or_default()
    })
}

/// A byte string as jaq writes one: `b"…"`, a quote as `\x22`, a backslash escaped.
fn byte_string() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        proptest::sample::select(&[b'[', b'"', b'\\', b'#', b'a'][..]),
        0..5,
    )
    .prop_map(|bytes| {
        let body: String = bytes
            .iter()
            .map(|&byte| match byte {
                b'"' => "\\x22".to_owned(),
                b'\\' => "\\\\".to_owned(),
                other => char::from(other).to_string(),
            })
            .collect();
        format!("b\"{body}\"")
    })
}

fn tree() -> impl Strategy<Value = Tree> {
    let leaf = prop_oneof![
        Just("null".to_owned()),
        any::<i32>().prop_map(|n| n.to_string()),
        text_string(),
        byte_string(),
    ]
    .prop_map(Tree::Leaf);
    leaf.prop_recursive(6, 64, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Tree::Arr),
            proptest::collection::vec((inner.clone(), inner), 0..4).prop_map(Tree::Obj),
        ]
    })
}

const GAPS: &[&str] = &["", " ", "\n\t", " # ]]}\"\\ [[{\n"];

proptest! {
    /// On a text jaq's reader reads, the measure is the depth the reader recurses to (the depth
    /// of the value it reads, but for a repeated key), and after each byte it holds exactly the
    /// brackets open there: never fewer than the reader recursed into, at the end of the text or
    /// cut anywhere in it.
    #[test]
    fn the_measure_never_counts_less_than_the_reader_recurses(
        value in tree(),
        gap in proptest::sample::select(GAPS),
    ) {
        let (mut text, mut open) = (Vec::new(), Vec::new());
        value.write(&mut text, &mut open, gap.as_bytes(), 0);
        let read = read::parse_single(&text);
        prop_assert!(read.is_ok(), "{}: {read:?}", String::from_utf8_lossy(&text));
        // The reader recurses into every entry; a repeated key keeps only the last one read.
        let read = read.map(|val| val_depth(&val)).unwrap_or_default();
        prop_assert!(read <= value.depth(), "{} > {}", read, value.depth());
        prop_assert_eq!(nesting(&text), value.depth());
        let mut nesting = Nesting::default();
        for (at, byte) in text.iter().enumerate() {
            nesting.read(std::slice::from_ref(byte), true);
            prop_assert_eq!(nesting.depth, open[at], "after byte {}", at);
        }
    }
}

/// `n` arrays around `1`, built without recursion.
fn arrays(n: usize) -> Val {
    (0..n).fold(Val::from(1_isize), |inner, _| {
        std::iter::once(inner).collect()
    })
}

/// A text holds as many levels as its brackets nest outside strings and comments, read in any
/// pieces: a quote escaped inside a string closes nothing, a comment ends at its line.
#[test]
fn the_measure_reads_strings_escapes_and_comments_as_the_reader_does() {
    for (text, levels) in [
        ("1", 0),
        ("[]", 1),
        ("[[1], {\"a\": [2]}]", 3),
        ("\"[[[\"", 0),
        ("[\"\\\"[[\", \"\\\\\", [1]]", 2),
        ("# [[[\n[1] # {{{", 1),
        ("b\"[\\x22[\" [{}]", 2),
        ("]]][[", 2),
        ("[\"unterminated [[[[", 1),
    ] {
        assert_eq!(nesting(text.as_bytes()), levels, "{text}");
        let mut pieces = Nesting::default();
        for piece in text.as_bytes().chunks(2) {
            pieces.read(piece, true);
        }
        assert_eq!(pieces.deepest, levels, "{text} read two bytes at a time");
    }
    // Written text has no comment: there a `#` is a byte like another.
    let mut written = Nesting::default();
    written.read(b"#\n[[", false);
    assert_eq!(written.deepest, 2);
    assert_eq!(check_input(b"[1]"), Ok(()));
    let deepest = "[".repeat(MAX_JSON_DEPTH) + &"]".repeat(MAX_JSON_DEPTH);
    assert_eq!(check_input(deepest.as_bytes()), Ok(()));
    assert_eq!(
        check_input(format!("[{deepest}]").as_bytes()),
        Err(TooNested::Input)
    );
}

/// A value at the bound is written as jaq writes it, and one more level is refused: emitted, or
/// carried by an error of each kind jaq writes around a value. A string full of brackets is no
/// level, and an error within the bound keeps jaq's words.
#[test]
fn a_value_at_the_bound_is_written_and_one_level_more_is_refused() {
    let deepest = arrays(MAX_JSON_DEPTH);
    let deeper = arrays(MAX_JSON_DEPTH + 1);
    assert_eq!(
        render(&deepest).as_deref(),
        Ok(deepest.to_string().as_str())
    );
    assert_eq!(render(&deeper), Err(TooNested::Output));
    let keyed = Val::obj([(deepest.clone(), Val::Null)].into_iter().collect());
    assert_eq!(render(&keyed), Err(TooNested::Output), "a key nests too");
    let brackets = Val::from("[{".repeat(300));
    assert_eq!(
        render(&brackets).as_deref(),
        Ok(brackets.to_string().as_str())
    );
    for error in [
        Error::new(deeper.clone()),
        Error::index(deeper.clone(), Val::from("a".to_owned())),
        Error::typ(deeper.clone(), "object"),
        Error::math(Val::from(1_isize), jaq_core::ops::Math::Add, deeper.clone()),
    ] {
        assert_eq!(
            render_error(&error),
            Err(TooNested::Error),
            "{:.40}",
            error.to_string()
        );
    }
    for error in [
        Error::new(deepest.clone()),
        Error::index(deepest, Val::from("a".to_owned())),
        Error::str("[{".repeat(300)),
    ] {
        assert_eq!(
            render_error(&error).as_deref(),
            Ok(error.to_string().as_str())
        );
    }
    assert_eq!(
        TooNested::Output.to_string(),
        "the output nests arrays and objects deeper than 127 levels (the depth JSON is read to): \
         return a flatter value"
    );
}

/// Every output of `program` over the text `input`, with the natives the engine installed before
/// `fromjson` was bounded (jaq's, as the capability policy admits them) or with [`natives`], each
/// rendered as text or as the error's message: at most ten, so a stream that never ends shows.
fn outputs(program: &str, input: &str, bounded: bool) -> Vec<String> {
    let ran = guarded(|segment| {
        let clock = jaq_core::load::parse(nika_cap::JQ_CLOCK_DEFS, |parser| parser.defs())
            .expect("the clock definitions parse");
        let defs = jaq_core::defs()
            .chain(jaq_std::defs().filter(|d| nika_cap::install_jq_definition(d.name)))
            .chain(jaq_json::defs())
            .chain(clock);
        let arena = Arena::default();
        let file = File {
            code: program,
            path: (),
        };
        let Ok(modules) = Loader::new(defs).load(&arena, file) else {
            panic!("{program} loads");
        };
        let before = jaq_core::funs()
            .chain(jaq_std::funs())
            .chain(jaq_json::funs())
            .filter(|f| nika_cap::install_jq_native(f.0));
        let clocked = Compiler::default().with_global_vars([nika_cap::JQ_RUN_START_VAR]);
        let filter = if bounded {
            clocked.with_funs(natives()).compile(modules)
        } else {
            clocked.with_funs(before).compile(modules)
        };
        let Ok(filter) = filter else {
            panic!("{program} compiles");
        };
        let ctx = segment.ctx(&filter.lut, Vars::new([Val::from(0_isize)]));
        filter
            .id
            .run((ctx, Val::from(input.to_owned())))
            .take(10)
            .map(|out| match out {
                Ok(value) => value.to_string(),
                Err(exception) => match exception.get_err() {
                    Ok(error) => format!("error: {error}"),
                    Err(other) => format!("exception: {other:?}"),
                },
            })
            .collect::<Vec<_>>()
    });
    ran.unwrap_or_else(|bound| panic!("{program}: {bound}"))
}

/// The names a native set installs, sorted.
fn names(natives: impl Iterator<Item = Fun<Guarded>>) -> Vec<&'static str> {
    let mut names: Vec<_> = natives.map(|f| f.0).collect();
    names.sort_unstable();
    names
}

/// The bounded `fromjson` is installed only where the capability policy admits `fromjson`: a
/// policy that withholds it installs none, and the engine's installs exactly what jaq's natives
/// were under it, and its own.
#[test]
fn fromjson_is_installed_only_where_the_policy_admits_it() {
    let stock = || {
        jaq_core::funs()
            .chain(jaq_std::funs())
            .chain(jaq_json::funs())
    };
    let withheld = names(natives_under(|name| {
        name != "fromjson" && nika_cap::install_jq_native(name)
    }));
    assert!(!withheld.contains(&"fromjson"), "{withheld:?}");
    let admitted = names(stock().filter(|f| f.0 != "fromjson" && nika_cap::install_jq_native(f.0)));
    let own = |name: &&str| {
        nika_cap::JQ_ENGINE_NATIVES
            .iter()
            .any(|(own, _)| own == name)
    };
    let withheld: Vec<_> = withheld.into_iter().filter(|name| !own(name)).collect();
    assert_eq!(withheld, admitted);
    assert_eq!(names(natives_under(|_| false)), Vec::<&str>::new());
    let engine = names(natives());
    let mut expected = names(stock().filter(|f| nika_cap::install_jq_native(f.0)));
    expected.extend(nika_cap::JQ_ENGINE_NATIVES.iter().map(|(name, _)| name));
    expected.sort_unstable();
    assert_eq!(engine, expected);
    assert!(engine.contains(&"fromjson"), "the policy admits it today");
}

/// The bounded `fromjson` is jaq's own within the bound: the same values, the same errors in
/// the same words, as lazily; where jaq repeats its first error, it ends there, and no consumer
/// reads past an error. A text past the bound is the jq error `try` catches.
#[test]
fn fromjson_streams_as_jaqs_own_within_the_bound() {
    for (program, input) in [
        ("fromjson", "1 2 [3]"),
        ("fromjson", "1 x"),
        ("[fromjson]", "1 2"),
        ("first(fromjson)", "1 x"),
        ("[limit(3; fromjson?)]", "1 x"),
        ("try fromjson catch .", "1 x"),
        ("try ([fromjson]) catch .", "\"a\\q[[[1]]]"),
        ("[fromjson | tostring]", "NaN Infinity -1e400"),
        ("fromjson", "{\"a\": [1, {\"b\": null}]} # done\n"),
        ("try fromjson catch .", ""),
        ("try fromjson catch .", "[1,"),
        ("fromjson | [.[] | try tonumber catch .]", "[\"1\", \"x\"]"),
    ] {
        let jaq = outputs(program, input, false);
        let engine = outputs(program, input, true);
        let first_error = jaq.iter().position(|out| out.starts_with("error"));
        let until_it = first_error.map_or(&jaq[..], |at| &jaq[..=at]);
        assert_eq!(engine, until_it, "{program} over {input:?}");
        if (program, input) == ("fromjson", "1 x") {
            assert_eq!(jaq.len(), 10, "jaq repeats its first error: {jaq:?}");
        }
    }
    let past = "[".repeat(MAX_JSON_DEPTH + 1);
    assert_eq!(
        outputs("try fromjson catch .", &past, true),
        ["\"cannot parse JSON nested deeper than 127 levels\""]
    );
    assert_eq!(outputs("fromjson", "0", true), ["0"]);
    assert_eq!(
        outputs("[1] | fromjson", "", true),
        ["error: cannot use [1] as string"]
    );
}
