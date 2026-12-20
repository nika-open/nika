// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The URL a sink law may CLASSIFY at check: the literal as written, and every
//! island over `const.*` or over an `inputs.*` entry with a declared string
//! default, then the path the WHATWG parser reads in it.
//!
//! This is a classification read, never a boundary verdict. A run can supply
//! another value for an input, so a boundary judged against its default would
//! claim what the run does not keep: [`crate::static_args`] resolves `const.*`
//! alone for that reason. A sink law asks what kind of artifact a URL names,
//! and a declared default names one; the run twin judges the URL it resolves.
//!
//! Carved out of `nika-check::data_sink` at the parent's 25k wall
//! (2026-12-07): the policy (the code-bearing classes, the door, the refusal)
//! stays there, and only this resolution moved.

use nika_schema::Spanned;
use nika_schema::expression::{NamespaceRef, expr_refs, scan_templates};
use nika_schema::raw::RawWorkflow;
use nika_schema::types::VarDecl;

/// Resolve a URL template at check: the literal as-is, and every island over
/// `const.*` (the author-fixed string) or `inputs.*` with a declared STRING
/// default. `None` when at least one island stays dynamic.
#[must_use]
pub fn resolve_static(template: &str, wf: &RawWorkflow) -> Option<String> {
    let islands = scan_templates(template).ok()?;
    if islands.is_empty() {
        return Some(template.to_owned());
    }
    let mut resolved = String::with_capacity(template.len());
    let mut cursor = 0_usize;
    for island in &islands {
        let refs = expr_refs(&island.expr);
        let [reference] = refs.as_slice() else {
            return None; // a computed island is not statically decidable
        };
        let value = match reference {
            NamespaceRef::Const(name) => const_string(wf, name)?,
            NamespaceRef::Inputs(name) => declared_string_default(&wf.inputs, name)?,
            _ => return None, // secrets · tasks.* · with.* — dynamic here
        };
        resolved.push_str(&template[cursor..island.start]);
        resolved.push_str(value);
        cursor = island.end;
    }
    resolved.push_str(&template[cursor..]);
    Some(resolved)
}

/// The URL's PATH (the classification surface · query and fragment carry no
/// verdict), read by the same WHATWG parser every other URL judgment reads.
#[must_use]
pub fn url_path(url: &str) -> Option<String> {
    url::Url::parse(url).ok().map(|u| u.path().to_owned())
}

/// A `const.<name>` string value: the bare literal, or the typed constant
/// whose `value:` rides `default` (nika-vocab `VarDecl`).
pub(crate) fn const_string<'a>(wf: &'a RawWorkflow, name: &str) -> Option<&'a str> {
    let (_, decl) = wf.consts.iter().find(|(n, _)| n.value == name)?;
    match decl {
        VarDecl::Untyped(serde_json::Value::String(s))
        | VarDecl::Typed {
            default: Some(serde_json::Value::String(s)),
            ..
        } => Some(s.as_str()),
        _ => None,
    }
}

/// A declared STRING default of an `inputs:` entry.
fn declared_string_default<'a>(
    declarations: &'a [(Spanned<String>, VarDecl)],
    name: &str,
) -> Option<&'a str> {
    let (_, decl) = declarations.iter().find(|(n, _)| n.value == name)?;
    match decl {
        VarDecl::Typed {
            default: Some(serde_json::Value::String(s)),
            ..
        } => Some(s.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    const TASK: &str = "tasks:\n  t:\n    infer: { model: mock/echo, prompt: hi }\n";

    fn resolved(head: &str, template: &str) -> Option<String> {
        let yaml = format!("nika: w\n{head}{TASK}");
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("parse");
        resolve_static(template, &wf)
    }

    #[test]
    fn a_literal_and_every_author_fixed_island_resolve() {
        assert_eq!(
            resolved("", "https://a.example.com/x.pkl").as_deref(),
            Some("https://a.example.com/x.pkl")
        );
        let head = "const:\n  host: \"https://a.example.com\"\ninputs:\n  file: { type: string, required: false, default: \"m.pkl\" }\n";
        assert_eq!(
            resolved(head, "${{ const.host }}/w/${{ inputs.file }}?v=1").as_deref(),
            Some("https://a.example.com/w/m.pkl?v=1")
        );
    }

    #[test]
    fn an_island_the_run_decides_stays_unresolved() {
        let head = "inputs:\n  file: { type: string }\n";
        assert_eq!(
            resolved(head, "https://a.example.com/${{ inputs.file }}"),
            None
        );
        assert_eq!(resolved("", "https://a.example.com/${{ secrets.k }}"), None);
        let head = "const:\n  n: 3\n";
        assert_eq!(resolved(head, "https://a.example.com/${{ const.n }}"), None);
    }

    #[test]
    fn the_path_is_what_the_whatwg_parser_reads() {
        assert_eq!(
            url_path("https://a.example.com/w/../m.PKL?x=1#f").as_deref(),
            Some("/m.PKL")
        );
        assert_eq!(url_path("not a url"), None);
    }
}
