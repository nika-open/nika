// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The effective-model judgments shared by snapshot admission and execution.

use std::collections::BTreeMap;

use nika_schema::raw::RawWorkflow;

/// Judge model resolution, thinking, capacity and the decision-model law before any workflow
/// effect.
///
/// An override replaces only the envelope default; explicit task models keep
/// their authority. This uses the same pure judges as the MODELS rung and
/// never probes credentials or calls a provider. A template without a known
/// literal default remains unjudged, as it does on the check surface.
#[must_use]
pub fn model_admission_findings(
    workflow: &RawWorkflow,
    model_override: Option<&str>,
) -> Vec<String> {
    model_admission_findings_over(workflow, model_override, &[])
}

/// The same judgments with effective operator endpoints injected by the host.
/// Probes are observations of configuration, not authority to call a model.
#[must_use]
pub fn model_admission_findings_over(
    workflow: &RawWorkflow,
    model_override: Option<&str>,
    probes: &[nika_providers::probe::ProviderProbe],
) -> Vec<String> {
    model_admission_findings_for_plan(workflow, model_override, probes, None)
}

/// The model law under the transport the plan selects for each task. Endpoint
/// configuration cannot grant catalog ownership to a model on a different,
/// selected harness path, and two tasks may run one model on two routes.
#[must_use]
pub fn model_admission_findings_for_plan(
    workflow: &RawWorkflow,
    model_override: Option<&str>,
    probes: &[nika_providers::probe::ProviderProbe],
    plan: Option<&nika_providers::ExecutionAccessPlan>,
) -> Vec<String> {
    let own_classify = nika_check::analyzer::classify_findings(workflow);
    let effective = model_override.map(|model| nika_check::with_model_override(workflow, model));
    let workflow = effective.as_ref().unwrap_or(workflow);
    let report = nika_check::check(workflow);
    let mut findings = Vec::new();
    for requirement in &report.requirements.models {
        let model = if requirement.model.contains("${{") {
            let Some(model) = nika_check::static_literal_of(workflow, &requirement.model)
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            model
        } else {
            requirement.model.as_str()
        };
        // With no frozen plan yet, a model named under a seat's own namespace waits for the
        // plan: the run's plan-bound gate judges it on the route it chose (#2371).
        if plan.is_none() && nika_providers::seat_namespace(model) {
            continue;
        }
        // Each task is judged on its own route: two tasks on one model may ride two.
        findings.extend(
            nika_providers::resolve_refusals_per_task(model, &requirement.tasks, probes, plan)
                .into_iter()
                .map(|(refusal, _)| format!("model `{model}`: {}", refusal.why)),
        );
    }
    // An alternative's own `model:` is judged as the selection's: the form law holds everywhere
    // (spec 01 §run · Declared alternatives); its route's offer is the plan's to judge.
    for (task, model) in nika_check::analyzer::alternative_task_models(workflow) {
        if let Some(refusal) = (nika_providers::resolve_refusal(&model))
            .filter(|refusal| refusal.code.is_some() && !nika_providers::seat_namespace(&model))
        {
            findings.push(format!("model `{model}` (task `{task}`): {}", refusal.why));
        }
    }
    findings.extend(
        nika_check::thinking_findings(workflow)
            .into_iter()
            .map(|finding| format!("task `{}`: {}", finding.task, finding.why)),
    );
    findings.extend(
        nika_check::capacity_findings(workflow)
            .into_iter()
            .map(|finding| format!("task `{}`: {}", finding.task, finding.why)),
    );
    // Spec 02 §Decision models: a decision model the operator's `--model` or a `model:` that
    // renders seats (a const, a declared default, as the resolver above reads them) is judged
    // before any provider call. The file's own literal findings are its check's, said there.
    let rendered = nika_check::analyzer::rendered_models(workflow, &BTreeMap::new());
    findings.extend(
        nika_check::analyzer::classify_findings(rendered.as_ref().unwrap_or(workflow))
            .into_iter()
            .filter(|finding| !own_classify.contains(finding))
            .map(|finding| {
                format!(
                    "task `{}`: {}: {}",
                    finding.task, finding.code, finding.detail
                )
            }),
    );
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_transport_keeps_unused_api_configuration_out_of_harness_admission() {
        use nika_providers::probe::{
            AccessClass, ExecutionLocus, ProviderProbe, ProviderReadiness,
        };

        let wf = workflow("openai/deepseek-v4-flash-0731", 512, None);
        let probes = [ProviderProbe::new(
            "openai",
            true,
            false,
            "",
            false,
            ProviderReadiness::new(
                true,
                false,
                None,
                None,
                false,
                ExecutionLocus::Remote,
                AccessClass::Api,
            ),
            "https://compatible.example/v1/chat/completions",
        )];
        assert!(model_admission_findings_over(&wf, None, &probes).is_empty());
        let plan = nika_providers::ExecutionAccessPlan::new(
            std::collections::BTreeMap::new(),
            Some("codex".into()),
            Some("codex".into()),
            None,
        );
        assert_eq!(
            model_admission_findings_for_plan(&wf, None, &probes, Some(&plan)),
            model_admission_findings(&wf, None),
        );
    }

    fn workflow(model: &str, tokens: u32, task_model: Option<&str>) -> RawWorkflow {
        let task_model = task_model.map_or_else(String::new, |m| format!(", model: {m}"));
        nika_schema::parse(
            &format!(
                "nika: capacity\nmodel: {model}\ntasks:\n  say:\n    infer: {{ prompt: hi, max_tokens: {tokens}{task_model} }}\n"
            ),
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    #[test]
    fn the_same_judges_refuse_reasoning_floor_capacity_and_unknown_provider() {
        for (model, cap, expected) in [
            ("openai/gpt-5.2", 32, "max_tokens"),
            ("openai/gpt-5.2", 200_000, "exceeds"),
            ("not-a-provider/model", 512, "model"),
        ] {
            let findings = model_admission_findings(&workflow(model, cap, None), None);
            assert!(!findings.is_empty(), "{model}/{cap} must refuse");
            assert!(findings.join(" ").contains(expected), "{findings:?}");
        }
    }

    #[test]
    fn an_override_repairs_the_envelope_but_never_an_explicit_task_model() {
        let envelope = workflow("openai/gpt-5.2", 32, None);
        assert!(model_admission_findings(&envelope, Some("mock/echo")).is_empty());
        let task = workflow("mock/echo", 32, Some("openai/gpt-5.2"));
        assert!(!model_admission_findings(&task, Some("mock/echo")).is_empty());
    }

    fn parse(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// #2368 · spec 02 §Decision models: a decision model the operator's `--model` or a const
    /// seats is refused where it cannot be asked, and admitted where a classification asks it; a
    /// literal one is its check's finding, never said twice.
    #[test]
    fn a_seated_decision_model_is_judged_where_it_is_asked() {
        let plain = parse("nika: d\ntasks:\n  t:\n    infer: { prompt: hi }\n");
        let constant = parse(
            "nika: d\nconst:\n  m: typesafe/jev-1.14.0\ntasks:\n  t:\n    infer: { prompt: hi, \
             model: \"${{ const.m }}\" }\n",
        );
        for (wf, model_override) in [(&plain, Some("typesafe/jev-1.14.0")), (&constant, None)] {
            let findings = model_admission_findings(wf, model_override);
            assert_eq!(findings.len(), 1, "{findings:?}");
            let finding = &findings[0];
            assert!(
                finding.starts_with("task `t`: NIKA-INFER-008: "),
                "{finding}"
            );
            assert!(
                finding.contains("`typesafe/jev-1.14.0`")
                    && finding.contains("is a decision model"),
                "{finding}"
            );
        }
        let classified = parse(
            "nika: d\nconst:\n  m: typesafe/jev-1.14.0\ntasks:\n  t:\n    infer:\n      prompt: \
             hi\n      model: \"${{ const.m }}\"\n      classify:\n        options:\n          \
             invoice: \"asks for payment\"\n",
        );
        assert_eq!(
            model_admission_findings(&classified, None),
            Vec::<String>::new()
        );
        let literal =
            parse("nika: d\ntasks:\n  t:\n    infer: { prompt: hi, model: typesafe/jev-1.14.0 }\n");
        assert_eq!(
            nika_check::analyzer::classify_findings(&literal).len(),
            1,
            "the check refuses it"
        );
        assert_eq!(
            model_admission_findings(&literal, None),
            Vec::<String>::new()
        );
    }

    /// An alternative's own `model:` is judged as the selection's at launch too (spec 01 §run ·
    /// Declared alternatives): a prefix the stdlib does not list refuses before any effect.
    #[test]
    fn an_alternative_whose_provider_is_unknown_is_refused_at_launch() {
        let wf = nika_schema::parse(
            "nika: listed\nmodel: openai/gpt-5.5\nrun:\n  access:\n    via: codex\n    \
             protocol: acp\n    fallback:\n      - { via: claude-code, protocol: acp, model: \
             fakecloud/agent-model }\ntasks:\n  greet:\n    agent: { prompt: hi }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture");
        let findings = model_admission_findings(&wf, None);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(
            findings[0].starts_with("model `fakecloud/agent-model` (task `greet`): "),
            "{}",
            findings[0]
        );
    }
}
