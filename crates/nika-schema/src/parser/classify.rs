// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `infer.classify:` — the closed shape of a bounded classification (spec `02-verbs.md`
//! §Classification), judged at parse: `options` (a mapping of 1 to 32 entries when `none` is
//! offered, 2 to 32 under `none: false`, or one whole `${{ }}` expression), `none` (a literal
//! boolean, default `true`) and `min_confidence` (a literal number, `0 < x <= 1`). A key present
//! with `null` is refused like a wrong type: an absent key is how a field says nothing.

use marked_yaml::types::{MarkedMappingNode, MarkedScalarNode, Node};
use nika_types::classify::{is_whole_expression, options_findings};

use super::Cx;
use crate::error::SchemaError;
use crate::raw::{Classify, ClassifyOptions};
use crate::source::Spanned;
use nika_vocab::keys::CLASSIFY_KEYS;

/// Parse `infer.classify:` when present.
pub(super) fn parse(
    cx: &Cx<'_>,
    body: &MarkedMappingNode,
) -> Result<Option<Spanned<Classify>>, SchemaError> {
    let Some(node) = body.get_node("classify") else {
        return Ok(None);
    };
    let Some(map) = node.as_mapping() else {
        return Err(refuse(
            cx,
            node,
            "must be a mapping `{ options, none?, min_confidence? }`",
        ));
    };
    cx.check_unknown_keys(map, CLASSIFY_KEYS, "`infer.classify:`")?;
    let offers_none = match map.get_node("none") {
        None => true,
        Some(value) => literal(value)
            .and_then(MarkedScalarNode::as_bool)
            .ok_or_else(|| refuse(cx, value, "`none:` is a literal boolean (default true)"))?,
    };
    let min_confidence = match map.get_node("min_confidence") {
        None => None,
        Some(value) => Some(floor(cx, value)?),
    };
    let Some(options_node) = map.get_node("options") else {
        return Err(SchemaError::MissingField {
            field: "infer.classify.options".to_owned(),
            span: cx.span(map.span()),
        });
    };
    let options = options(cx, options_node, offers_none)?;
    let mut classify = Classify::new(options);
    classify.none = offers_none;
    classify.min_confidence = min_confidence;
    Ok(Some(Spanned::new(classify, cx.span_or_zero(node.span()))))
}

/// `options:` — a literal mapping judged by the options law, or one whole `${{ }}` expression.
fn options(cx: &Cx<'_>, node: &Node, offers_none: bool) -> Result<ClassifyOptions, SchemaError> {
    if let Some(mapping) = node.as_mapping() {
        let mut entries = Vec::with_capacity(mapping.len());
        let mut criteria: Vec<(String, Option<String>)> = Vec::with_capacity(mapping.len());
        for (key, value) in mapping.iter() {
            let criterion = value.as_scalar().filter(|scalar| is_text(scalar));
            criteria.push((
                key.as_str().to_owned(),
                criterion.map(|c| c.as_str().to_owned()),
            ));
            if let Some(criterion) = criterion {
                entries.push((
                    Spanned::new(key.as_str().to_owned(), cx.span_or_zero(key.span())),
                    Spanned::new(
                        criterion.as_str().to_owned(),
                        cx.span_or_zero(criterion.span()),
                    ),
                ));
            }
        }
        let findings = options_findings(
            criteria.iter().map(|(k, c)| (k.as_str(), c.as_deref())),
            offers_none,
        );
        if !findings.is_empty() {
            return Err(SchemaError::Validation {
                message: format!(
                    "`infer.classify:` {} (02 §Classification)",
                    findings.join(" · ")
                ),
                span: cx.span(node.span()),
            });
        }
        return Ok(ClassifyOptions::Literal(entries));
    }
    match node.as_scalar() {
        Some(scalar) if is_whole_expression(scalar.as_str()) => Ok(ClassifyOptions::Expression(
            Spanned::new(scalar.as_str().to_owned(), cx.span_or_zero(scalar.span())),
        )),
        _ => Err(refuse(
            cx,
            node,
            "`options:` is a mapping of option key to criterion, or one whole `${{ }}` \
             expression that renders to one (it begins with `${{`, ends with `}}` and holds no \
             `}}` before its end)",
        )),
    }
}

/// `min_confidence:` — a literal number, `0 < x <= 1`: a `${{ }}`, a quoted number or `null` is
/// refused, as in `max_tokens`.
fn floor(cx: &Cx<'_>, node: &Node) -> Result<Spanned<f64>, SchemaError> {
    let value = literal(node)
        .and_then(|scalar| scalar.as_str().parse::<f64>().ok())
        .filter(|x| x.is_finite() && *x > 0.0 && *x <= 1.0)
        .ok_or_else(|| {
            refuse(
                cx,
                node,
                "`min_confidence:` is a literal number, 0 < x <= 1 (the least confidence the \
                 task accepts)",
            )
        })?;
    Ok(Spanned::new(value, cx.span_or_zero(node.span())))
}

/// A plain (unquoted) scalar: the only form a literal boolean or number takes.
fn literal(node: &Node) -> Option<&MarkedScalarNode> {
    node.as_scalar().filter(|scalar| scalar.may_coerce())
}

/// Whether a criterion scalar is text: a quoted scalar always is; a plain one is unless YAML
/// reads it as a null, a boolean or a number.
fn is_text(scalar: &MarkedScalarNode) -> bool {
    if !scalar.may_coerce() {
        return true;
    }
    let text = scalar.as_str();
    !(matches!(text, "" | "~" | "null" | "Null" | "NULL")
        || scalar.as_bool().is_some()
        || text.parse::<f64>().is_ok())
}

fn refuse(cx: &Cx<'_>, node: &Node, why: &str) -> SchemaError {
    SchemaError::Validation {
        message: format!("`infer.classify:` {why} (02 §Classification)"),
        span: cx.span(node.span()),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use std::fmt::Write as _;

    use crate::error::SchemaError;
    use crate::parser::{ParseMode, parse};
    use crate::raw::{ClassifyOptions, RawAction};
    use crate::source::FileId;

    fn classify_of(body: &str) -> Result<crate::raw::Classify, SchemaError> {
        let yaml =
            format!("nika: c\ntasks:\n  kind:\n    infer:\n      prompt: \"Which?\"\n{body}");
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict)?;
        let RawAction::Infer(infer) = &wf.tasks[0].value.action else {
            panic!("an infer task");
        };
        Ok(infer.classify.clone().expect("classify").value)
    }

    fn refused(body: &str) -> String {
        match classify_of(body) {
            Err(error) => {
                let code = error.spec_code().to_string();
                assert!(code.starts_with("NIKA-PARSE-"), "{code}: {error}");
                error.to_string()
            }
            Ok(classify) => panic!("accepted {classify:?}"),
        }
    }

    #[test]
    fn a_literal_mapping_keeps_its_entries_and_defaults() {
        let classify = classify_of(
            "      classify:\n        options:\n          invoice: \"asks for payment\"\n          \
             receipt: confirms a payment\n        min_confidence: 0.7\n",
        )
        .expect("valid");
        assert!(classify.none);
        assert_eq!(classify.min_confidence.as_ref().map(|f| f.value), Some(0.7));
        let ClassifyOptions::Literal(entries) = &classify.options else {
            panic!("literal");
        };
        let pairs: Vec<(&str, &str)> = entries
            .iter()
            .map(|(k, c)| (k.value.as_str(), c.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("invoice", "asks for payment"),
                ("receipt", "confirms a payment")
            ]
        );
        assert_eq!(
            classify.offered_keys().expect("literal"),
            ["invoice", "receipt", "none"]
        );
    }

    #[test]
    fn a_whole_expression_renders_at_run() {
        let classify = classify_of(
            "      classify:\n        options: \"${{ inputs.labels }}\"\n        none: false\n",
        )
        .expect("valid");
        assert!(!classify.none);
        assert!(
            matches!(&classify.options, ClassifyOptions::Expression(e) if e.value == "${{ inputs.labels }}")
        );
        assert_eq!(classify.offered_keys(), None);
    }

    #[test]
    fn every_breach_of_the_shape_is_a_parse_refusal() {
        let two = "        options:\n          a: \"x\"\n          b: \"y\"\n";
        let beside = |line: &str| format!("{two}        {line}\n");
        let cases: Vec<(String, &str)> = vec![
            (
                "        options:\n          a: \"x\"\n        none: false\n".into(),
                "2 to 32",
            ),
            (
                "        options:\n          product-page: \"x\"\n".into(),
                "^[a-z]",
            ),
            (
                "        options:\n          a: \"x\"\n          none: \"y\"\n".into(),
                "reserves",
            ),
            (
                "        options:\n          a: \"x\"\n          b: \"\"\n".into(),
                "non-empty",
            ),
            (
                "        options:\n          a: \"x\"\n          b: 5\n".into(),
                "non-empty",
            ),
            (
                "        options:\n          a: \"x\"\n          b:\n".into(),
                "non-empty",
            ),
            (beside("none: \"yes\""), "literal boolean"),
            (beside("none: \"true\""), "literal boolean"),
            (beside("min_confidence: 0"), "0 < x <= 1"),
            (beside("min_confidence: 1.5"), "0 < x <= 1"),
            (beside("min_confidence: null"), "0 < x <= 1"),
            (beside("min_confidence: \"0.7\""), "0 < x <= 1"),
            (beside("min_confidence: \"${{ inputs.f }}\""), "0 < x <= 1"),
            (
                "        options: \"${{ inputs.a }} ${{ inputs.b }}\"\n".into(),
                "one whole",
            ),
            ("        options: null\n".into(), "one whole"),
            ("        options: {}\n".into(), "holds 0 entries"),
        ];
        for (body, why) in cases {
            let message = refused(&format!("      classify:\n{body}"));
            assert!(message.contains(why), "{body:?} → {message}");
        }
    }

    #[test]
    fn an_unknown_key_is_parse_005_and_a_missing_options_is_refused() {
        let unknown = classify_of(
            "      classify:\n        options:\n          a: \"x\"\n        multi: true\n",
        )
        .expect_err("unknown key");
        assert_eq!(unknown.spec_code().to_string(), "NIKA-PARSE-005");
        let missing = classify_of("      classify:\n        none: true\n").expect_err("missing");
        assert!(
            missing.to_string().contains("classify.options"),
            "{missing}"
        );
    }

    #[test]
    fn classify_beside_schema_is_refused_at_parse() {
        let error = classify_of(
            "      schema: { type: object }\n      classify:\n        options:\n          a: \"x\"\n",
        )
        .expect_err("both shapes");
        assert_eq!(error.spec_code().to_string(), "NIKA-PARSE-019");
        assert!(error.to_string().contains("keep one"), "{error}");
    }

    #[test]
    fn thirty_two_options_and_a_floor_of_one_are_the_bounds() {
        let mut options = String::new();
        for i in 0..32 {
            let _ = writeln!(options, "          k{i:02}: \"criterion {i}\"");
        }
        let classify = classify_of(&format!(
            "      classify:\n        options:\n{options}        min_confidence: 1\n"
        ))
        .expect("the bounds are valid");
        assert_eq!(classify.offered_keys().map(|k| k.len()), Some(33));
        let more = format!("{options}          k32: \"criterion 32\"\n");
        assert!(
            refused(&format!("      classify:\n        options:\n{more}")).contains("33 entries")
        );
    }
}
