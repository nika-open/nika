// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Harness images `draw:` at parse: `images.draw` is `{ model, max? }`, the model a
//! literal `<provider>/<model>` with a provider `nika:image_generate` takes, `max` an integer
//! from 1 to 4 (1 when absent). Anything else is `NIKA-PARSE` before any judgment.

use crate::error::SchemaError;
use crate::parser::{ParseMode, parse};
use crate::raw::{RawAction, RawAgentDraw, RawAgentImages};
use crate::source::FileId;

fn parse_strict(yaml: &str) -> Result<crate::raw::RawWorkflow, SchemaError> {
    parse(yaml, FileId::new(0), ParseMode::Strict)
}

/// One `agent:` task whose `images:` holds `body` (indented under the field).
fn agent(body: &str) -> String {
    format!(
        "nika: drawn\ninputs:\n  image_model: {{ type: string, default: \"gpt-image-2\" }}\n\
         tasks:\n  banner:\n    agent:\n      prompt: \"Draw a banner\"\n      images:\n{body}"
    )
}

/// The parsed `images:` of the workflow's only task, an `agent:`.
fn images_of(yaml: &str) -> RawAgentImages {
    let wf = parse_strict(yaml).expect("the shape parses");
    let RawAction::Agent(action) = &wf.tasks[0].value.action else {
        panic!("an agent task");
    };
    action.images.clone().expect("images declared").value
}

fn draw_of(yaml: &str) -> RawAgentDraw {
    images_of(yaml).draw.expect("draw declared").value
}

#[test]
fn a_draw_keeps_its_model_and_its_bound_beside_a_save() {
    let images = images_of(&agent(
        "        draw: { model: \"openai/gpt-image-2\", max: 2 }\n        save: \
         \"./out/banner.png\"\n",
    ));
    assert_eq!(images.save.expect("save").value, "./out/banner.png");
    let draw = images.draw.expect("draw").value;
    assert_eq!(draw.model.value, "openai/gpt-image-2");
    assert_eq!(draw.max.as_ref().map(|max| max.value), Some(2));
    assert_eq!(draw.max_images(), 2);
    assert_eq!(draw.provider_model(), Some(("openai", "gpt-image-2")));
    assert_eq!(RawAgentDraw::TOOL, "nika:image_generate");
}

#[test]
fn an_absent_max_draws_one_image_and_every_provider_of_the_builtin_parses() {
    for provider in ["local", "openai", "gemini", "xai", "mock"] {
        let draw = draw_of(&agent(&format!(
            "        draw: {{ model: \"{provider}/some-model\" }}\n"
        )));
        assert_eq!(draw.max, None, "{provider}");
        assert_eq!(draw.max_images(), 1, "{provider}");
        assert_eq!(draw.provider_model(), Some((provider, "some-model")));
    }
    for max in 1..=4_u8 {
        let draw = draw_of(&agent(&format!(
            "        draw: {{ model: \"mock/mock-image-1\", max: {max} }}\n"
        )));
        assert_eq!(draw.max_images(), max);
    }
    let draw = draw_of(&agent(
        "        draw: { model: \"local/flux/schnell-q4\" }\n",
    ));
    assert_eq!(
        draw.provider_model(),
        Some(("local", "flux/schnell-q4")),
        "only the first `/` separates the provider"
    );
    assert!(
        images_of(&agent("        save: \"./out/a.png\"\n"))
            .draw
            .is_none(),
        "draw is opt-in"
    );
}

/// The fixture shapes of verbs-shape 043 to 047 and their neighbours: each refused at parse
/// with its exact code, and a message that names the rule.
#[test]
fn a_draw_outside_its_shape_is_refused_at_parse() {
    for (body, code, says) in [
        (
            "        draw: { model: \"openai/gpt-image-2\", max: 5 }\n",
            "NIKA-PARSE-019",
            "an integer from 1 to 4",
        ),
        (
            "        draw: { model: \"openai/gpt-image-2\", max: 0 }\n",
            "NIKA-PARSE-019",
            "an integer from 1 to 4",
        ),
        (
            "        draw: { model: \"openai/gpt-image-2\", max: -1 }\n",
            "NIKA-PARSE-019",
            "an integer from 1 to 4",
        ),
        (
            "        draw: { model: \"openai/gpt-image-2\", max: two }\n",
            "NIKA-PARSE-019",
            "an integer from 1 to 4",
        ),
        (
            "        draw: { model: \"openai/gpt-image-2\", max: 300 }\n",
            "NIKA-PARSE-019",
            "an integer from 1 to 4",
        ),
        (
            "        draw: { model: \"acme/painter-1\" }\n",
            "NIKA-PARSE-019",
            "does not take",
        ),
        (
            "        draw: { model: \"gpt-image-2\" }\n",
            "NIKA-PARSE-019",
            "`<provider>/<model>`",
        ),
        (
            "        draw: { model: \"openai/\" }\n",
            "NIKA-PARSE-019",
            "must name a model after its provider",
        ),
        (
            "        draw: { model: \"openai/gpt image\" }\n",
            "NIKA-PARSE-019",
            "no whitespace",
        ),
        (
            "        draw: { model: \"openai/${{inputs.image_model}}\" }\n",
            "NIKA-PARSE-019",
            "a literal, never",
        ),
        (
            "        draw: { model: \"${{ inputs.image_model }}\" }\n",
            "NIKA-PARSE-019",
            "a literal, never",
        ),
        (
            "        draw: { model: \"openai/gpt-image-2\", quality: high }\n",
            "NIKA-PARSE-005",
            "quality",
        ),
        (
            "        draw: { max: 1 }\n",
            "NIKA-PARSE-018",
            "images.draw.model",
        ),
        (
            "        draw: \"openai/gpt-image-2\"\n",
            "NIKA-PARSE-019",
            "must be a mapping",
        ),
    ] {
        let err = parse_strict(&agent(body)).expect_err("refused at parse");
        assert_eq!(err.spec_code().to_string(), code, "{body}: {err}");
        assert!(err.to_string().contains(says), "{body}: {err}");
    }
}

/// The `images:` keyset now names `draw`: an unknown key's teaching lists both fields.
#[test]
fn an_unknown_images_key_is_taught_both_fields() {
    let err = parse_strict(&agent("        draws: { model: \"openai/gpt-image-2\" }\n"))
        .expect_err("refused at parse");
    assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-005", "{err}");
    let SchemaError::UnknownField {
        field, suggestion, ..
    } = &err
    else {
        panic!("an unknown field: {err}");
    };
    assert_eq!(field, "draws");
    assert_eq!(suggestion.as_deref(), Some("draw"));
}
