// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Pure permit projection for an answered literal endpoint or path. The compile core still
//! selects the answer, proves its literal replacement, emits source and runs Check; no effect
//! occurs here.

use crate::fidelity::resolution::public_address;
use nika_types::net;
use serde_json::{Value, json};

/// Complete the one empty entry (`""`) a seat left on one side of `permits.fs` (`read` ·
/// `write`) while a path was asked, in place: the capability inference's `introduced` paths on
/// that side, each the answer of one of the questions `keys` (its constant), in the keys' order.
/// Every other entry is kept. No empty entry or two, or an introduced path no question answered,
/// grants nothing.
pub fn grant_paths(after: &mut Value, side: &str, keys: &[&str], introduced: &[String]) -> bool {
    let mut answered: Vec<String> = Vec::new();
    for slug in keys.iter().filter_map(|key| key.strip_prefix("const.")) {
        let path = after["const"][slug]
            .as_str()
            .filter(|path| introduced.iter().any(|p| p == path));
        if let Some(path) = path.filter(|path| !answered.iter().any(|p| p == path)) {
            answered.push(path.to_owned());
        }
    }
    let list = after.pointer_mut(&format!("/permits/fs/{side}"));
    let whole = !answered.is_empty() && answered.len() == introduced.len();
    let Some(list) = list.and_then(Value::as_array_mut).filter(|_| whole) else {
        return false;
    };
    let mut blanks = (list.iter().enumerate()).filter(|(_, entry)| entry.as_str() == Some(""));
    let (Some((at, _)), None) = (blanks.next(), blanks.next()) else {
        return false;
    };
    let rest = list.split_off(at);
    list.extend(answered.into_iter().map(Value::String));
    list.extend(rest.into_iter().skip(1));
    true
}

/// Add the host of an answered URL to `permits.net.http` when a `nika:fetch` url or a
/// `nika:notify` target reads exactly that answer (`${{ const.<slug> }}`), or when a
/// `nika:fetch` url starts with it (`composed_host`), and return the host added. An absent
/// list and its absent parents are created, an empty or stated one is extended; an answer no
/// such argument reads, a wildcard, credentials, another scheme, a host of a private network or
/// an ancestor of another type grants nothing.
pub fn grant_host(after: &mut Value, slug: &str, value: &Value) -> Option<String> {
    let answer = value.as_str()?;
    let constant = format!("${{{{ const.{slug} }}}}");
    let granted = |task: &Value| {
        let args = &task["invoke"]["args"];
        match task["invoke"]["tool"].as_str() {
            Some("nika:fetch") if args["url"] == constant.as_str() => whole_host(answer),
            Some("nika:fetch") => composed_host(args["url"].as_str()?, &constant, answer),
            Some("nika:notify") if args["target"] == constant.as_str() => whole_host(answer),
            _ => None,
        }
    };
    let host = after["tasks"].as_object()?.values().find_map(granted)?;
    let list = member(after, "permits", json!({}))
        .and_then(|permits| member(permits, "net", json!({})))
        .and_then(|net| member(net, "http", json!([])))
        .and_then(Value::as_array_mut)?;
    if list.iter().any(|h| h.as_str() == Some(host.as_str())) {
        return None;
    }
    list.push(Value::String(host.clone()));
    Some(host)
}

/// The host an address read whole grants: the answer's own, never a wildcard, and never one the
/// fetch floor refuses, an exact loopback literal aside (the declassification a person states by
/// naming it, `nika_types::net::is_exact_loopback_literal`).
fn whole_host(answer: &str) -> Option<String> {
    host_of(answer)
        .filter(|host| !host.contains('*'))
        .filter(|host| !net::host_is_blocked(host) || net::is_exact_loopback_literal(host))
        .map(str::to_owned)
}

/// The host a fetch url composed after an answered base address grants
/// (`${{ const.<slug> }}/repos/…`). The answer alone settles it: the url starts with the
/// constant, and what follows cannot move the host, because it opens a path, a query or a
/// fragment, or the answer already did. The answer names a public http(s) host
/// ([`public_address`]) in plain ASCII, with nothing another parser reads differently; this
/// machine and every private network stay the author's to state.
fn composed_host(url: &str, constant: &str, answer: &str) -> Option<String> {
    let rest = url.strip_prefix(constant)?;
    let closes = |text: &str| text.contains(['/', '?', '#']);
    let (_, address) = answer.split_once("://")?;
    let settled = rest.starts_with(['/', '?', '#']) || closes(address);
    let plain = answer.is_ascii()
        && !answer.contains(|c: char| c.is_ascii_whitespace() || c.is_ascii_control());
    if !settled || !plain || public_address(answer).is_err() {
        return None;
    }
    host_of(answer)
        .filter(|host| !host.contains('*'))
        .map(str::to_ascii_lowercase)
}

/// The member `key` of an object, created as `empty` when absent; none when `value` is no object.
fn member<'a>(value: &'a mut Value, key: &str, empty: Value) -> Option<&'a mut Value> {
    Some(value.as_object_mut()?.entry(key).or_insert(empty))
}

/// The host of an `http(s)://` URL, without its port: the form `permits.net.http` lists (the
/// assembler grants `url.host_str()`; the loopback declassification compares exact hosts). None
/// for an authority with credentials or a backslash, whose host two parsers read differently.
fn host_of(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains(['@', '\\']) {
        return None;
    }
    let host = if authority.starts_with('[') {
        authority
            .find(']')
            .map_or(authority, |close| &authority[..=close])
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A candidate whose asked `const.payload_path` was answered `out/notification.json` and whose
    /// `const.note` was answered `./secret.txt`, its write side `write`, its read side stated.
    fn answered(write: &Value) -> Value {
        json!({"const": {"payload_path": "out/notification.json", "note": "./secret.txt"},
            "permits": {"fs": {"read": ["world/source.json"], "write": write}}})
    }

    /// The inferred path an answered question supplies completes its side's one empty entry in
    /// place, every other entry kept, the other side untouched. No empty entry or two, no path
    /// introduced, or an introduced path no question answered grants nothing and changes nothing.
    #[test]
    fn an_answered_path_completes_its_sides_one_empty_entry_in_place() {
        let keys = ["const.payload_path", "const.note"];
        let introduced = ["out/notification.json".to_owned()];
        for (before, after) in [
            (
                json!(["out/report.json", ""]),
                json!(["out/report.json", "out/notification.json"]),
            ),
            (
                json!(["", "out/report.json"]),
                json!(["out/notification.json", "out/report.json"]),
            ),
            (json!([""]), json!(["out/notification.json"])),
        ] {
            let mut doc = answered(&before);
            assert!(
                grant_paths(&mut doc, "write", &keys, &introduced),
                "{before}"
            );
            assert_eq!(doc["permits"]["fs"]["write"], after, "{before}");
            assert_eq!(doc["permits"]["fs"]["read"], json!(["world/source.json"]));
        }
        let mut doc = answered(&json!(["out/report.json", ""]));
        assert!(!grant_paths(&mut doc, "read", &keys, &introduced));
        let unanswered = [
            "out/notification.json".to_owned(),
            "out/other.json".to_owned(),
        ];
        for (write, introduced) in [
            (json!(["", ""]), &introduced[..]),
            (json!(["out/report.json"]), &introduced[..]),
            (json!(["out/report.json", ""]), &[][..]),
            (json!(["out/report.json", ""]), &unanswered[..]),
        ] {
            let mut doc = answered(&write);
            assert!(
                !grant_paths(&mut doc, "write", &keys, introduced),
                "{write}"
            );
            assert_eq!(doc["permits"]["fs"]["write"], write, "{write}");
        }
        // Content answered by another question supplies nothing.
        let mut doc = answered(&json!(["out/report.json", ""]));
        assert!(!grant_paths(
            &mut doc,
            "write",
            &["const.note"],
            &introduced
        ));
        // Two questions answering paths on one side complete its one empty entry, in their order.
        let both = ["out/a.json".to_owned(), "out/b.json".to_owned()];
        let mut doc = json!({"const": {"b_path": "out/b.json", "a_path": "out/a.json"},
            "permits": {"fs": {"write": ["out/report.json", ""]}}});
        let order = ["const.b_path", "const.a_path"];
        assert!(grant_paths(&mut doc, "write", &order, &both));
        let completed = json!(["out/report.json", "out/b.json", "out/a.json"]);
        assert_eq!(doc["permits"]["fs"]["write"], completed);
    }

    #[test]
    fn an_answered_url_grants_its_host_without_its_port() {
        assert_eq!(
            host_of("https://hooks.example.invalid/recap"),
            Some("hooks.example.invalid")
        );
        assert_eq!(host_of("http://127.0.0.1:8793/hook"), Some("127.0.0.1"));
        assert_eq!(host_of("http://[::1]:8080/x"), Some("[::1]"));
        assert_eq!(host_of("./out/report.md"), None);
        let notify = json!({"send": {"invoke": {"tool": "nika:notify",
            "args": {"target": "${{ const.endpoint }}"}}}});
        let fetch = json!({"get": {"invoke": {"tool": "nika:fetch",
            "args": {"url": "${{ const.endpoint }}"}}}});
        let recap = json!("https://hooks.example.invalid/recap");
        let host = Some("hooks.example.invalid".to_owned());
        let empty = json!({"net": {"http": []}});
        // A notify target or a fetch url read whole grants into the stated list or into one created
        // with its absent parents; a host already listed stays, once.
        for permits in [
            empty.clone(),
            json!({}),
            json!({"fs": {}}),
            json!({"net": {}}),
        ] {
            for tasks in [&notify, &fetch] {
                let mut doc = json!({"permits": permits.clone(), "tasks": tasks});
                assert_eq!(grant_host(&mut doc, "endpoint", &recap), host, "{doc}");
                let again = json!("https://hooks.example.invalid/again");
                assert_eq!(grant_host(&mut doc, "endpoint", &again), None);
                assert_eq!(
                    doc["permits"]["net"]["http"],
                    json!(["hooks.example.invalid"])
                );
            }
        }
        let mut bare = json!({"tasks": notify});
        assert_eq!(grant_host(&mut bare, "endpoint", &recap), host);
        assert_eq!(
            bare["permits"]["net"]["http"],
            json!(["hooks.example.invalid"])
        );
        let mut kept =
            json!({"permits": {"net": {"http": ["api.example.invalid"]}}, "tasks": notify});
        assert_eq!(grant_host(&mut kept, "endpoint", &recap), host);
        let both = json!(["api.example.invalid", "hooks.example.invalid"]);
        assert_eq!(kept["permits"]["net"]["http"], both);
        // Nothing reads the answer whole as a net argument, and a documentation name names no
        // live address to compose from: nothing is granted or created.
        let partial = json!({"get": {"invoke": {"tool": "nika:fetch",
            "args": {"url": "${{ const.endpoint }}/contacts"}}}});
        let other = json!({"send": {"invoke": {"tool": "nika:notify",
            "args": {"target": "${{ const.other }}"}}}});
        let message = json!({"send": {"invoke": {"tool": "nika:notify",
            "args": {"target": "https://fixed.invalid/", "message": "${{ const.endpoint }}"}}}});
        for tasks in [json!({}), partial, other, message] {
            for permits in [empty.clone(), json!({})] {
                let mut doc = json!({"permits": permits.clone(), "tasks": tasks});
                assert_eq!(grant_host(&mut doc, "endpoint", &recap), None, "{doc}");
                assert_eq!(doc["permits"], permits, "{doc}");
            }
        }
        // A wildcard host, another scheme, credentials or a host of a private network grants
        // nothing.
        for answer in [
            "https://*.example.invalid/x",
            "ftp://hooks.example.invalid/x",
            "https://user:secret@hooks.example.invalid/x",
            "https://hooks.example.invalid\\@other.invalid/x",
            "http://10.0.0.5/x",
            "http://169.254.169.254/x",
        ] {
            let mut doc = json!({"permits": {}, "tasks": notify});
            let granted = grant_host(&mut doc, "endpoint", &json!(answer));
            assert_eq!(granted, None, "{answer}");
            assert_eq!(doc["permits"], json!({}), "{answer}");
        }
        // An ancestor of another type fails closed: no panic, no grant, nothing replaced.
        for permits in [
            json!("x"),
            json!({"net": []}),
            json!({"net": "y"}),
            json!({"net": {"http": {}}}),
            json!({"net": {"http": "z"}}),
        ] {
            let mut doc = json!({"permits": permits.clone(), "tasks": notify});
            assert_eq!(grant_host(&mut doc, "endpoint", &recap), None, "{permits}");
            assert_eq!(doc["permits"], permits, "{permits}");
        }
    }
}
