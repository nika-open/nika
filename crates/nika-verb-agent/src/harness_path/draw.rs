// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's own image tool on a seat session (spec 02 §Harness images, `draw:`).
//!
//! Before the session: a task that declares `images.draw:` on a seat whose application brings
//! an image channel of its own, or on one given no server (the runtime gives one to the
//! `claude-code` seat alone), is refused `NIKA-INFER-006`; otherwise the seat's server is
//! opened for this attempt and its mount rides the session's request. The desk lives as long
//! as the attempt: dropping it stops the server.
//!
//! During the session, each call of the tool is served on the session's own read, in the order
//! the calls arrive, so its frames fall among the session's and its image is delivered in order
//! with the images the seat sends; the session's own beats ready first are read first. A call
//! after the last turn, or once the task's stop is asked, is refused. Per call, in this order:
//!
//! 1. A call past `max:` on the attempt (a repair turn included) is refused: `max:` counts the
//!    calls whose request went out, not those refused before it.
//! 2. Its references, when it names some: each must be a session path, then each is read through
//!    `nika:read` (a contained binary read of at most 6 MiB), whose own judgment against
//!    `permits.fs.read` is journaled as the read's `permit_checked` frame when the reference is
//!    judged, before the call's record (on a seat that witnesses its reads); 8 MiB together;
//!    each a PNG, JPEG or WebP read from its bytes, since the builtin's `edit` mode takes no
//!    GIF. A refused reference refuses the call before any request: nothing past it is read
//!    and nothing is drawn. A reference outside `permits.fs.read` fails the task instead
//!    (`NIKA-SEC-004`).
//! 3. The call is admitted under a hold of its quote against the run's ceiling, the agent loop's
//!    own C-D3 allowance; refused, nothing is sent, and the task fails `NIKA-AGENT-008`.
//! 4. `nika:image_generate` runs once, `n: 1`, on the declared model (`edit` with the
//!    references), with the engine's own argument: it writes no file and no manifest and returns
//!    the bytes, within about ten minutes. A call the builtin refuses before its request (its
//!    arguments as written, a provider the run cannot reach) is refused with its own rule; a
//!    call in flight when the stop is asked is cut. The hold settles at the call's metered cost
//!    (a cut paid call's stays charged, its spend unknown), and the spend rides the task's
//!    output or its failure.
//!
//! Each call answered writes one `nika.draw` request record (`nika-draw-<n>`), and each image
//! drawn one `engine_draw` observation after it; each record says whether its request was sent.
//! Every tool error states the rule alone: no path the agent named or the engine resolved, and
//! no words of the provider's. A refusal that fails the task (a cost cap, a read boundary) is no
//! tool error: the call's lane drops unanswered, so the seat hears only that the call was not
//! served, never the cap or the boundary.
//!
//! The client answers an ask about the tool itself; its decision reaches the verb as a beat,
//! journaled here as the ask's `permit_checked` frame (`allowed`; `refused` for an ask after
//! the stop, which the client answers `cancelled`), before the call's row, at
//! any point of the session.

use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nika_kernel::ai::harness::{
    DrawAnswer, DrawCall, DrawCallStream, DrawRequest, EngineToolSession, HarnessError,
    HarnessEvent, HarnessEventStream, HarnessImage, HarnessImageRequest, HarnessToolMount,
    ImageReferences, ToolCallStatus,
};
use nika_types::media::{
    CONTAINED_READ_ARG, ENGINE_DRAW_ARG, IMAGE_MAX_BYTES, ImageType, VISION_MAX_TOTAL_BYTES,
};
use nika_verb_invoke::{InvokeInput, InvokeOutput, InvokeVerb, VerbInvokeError};
use serde_json::{Value, json};
use sha2::Digest as _;

use super::{BuiltinCall, HarnessSeat, ReadWitness, Session, harness_err};
use crate::media_cap::MediaAllowance;
use crate::{AgentDraw, AgentEvent, AgentInput, AgentObserver, VerbAgentError};

#[cfg(test)]
mod tests;

/// The builtin each call runs.
const TOOL: &str = "nika:image_generate";
/// The builtin that reads a reference.
const READ: &str = "nika:read";
/// The longest a call may take: the builtin's own longest request deadline, ten minutes.
const DRAW_TIMEOUT: Duration = Duration::from_secs(600);
/// The rule an ask about the tool is allowed by (spec 02 §Harness images, *The permission*).
const SERVES_THE_TOOL: &str = "images.draw serves the tool";

/// A call past `max:`.
const PAST_MAX: &str =
    "a call past `images.draw.max` on this attempt is refused; nothing was drawn";
/// A reference that is no session path.
const NOT_SESSION_PATH: &str = "a reference that is no path in the session directory is refused; \
     nothing was read or drawn";
/// A reference outside `permits.fs.read`.
const OUTSIDE_READ: &str = "a reference outside `permits.fs.read` is refused; nothing was drawn";
/// A reference past a limit.
const PAST_LIMIT: &str = "a reference past the limits (6 MiB each, 8 MiB together) is refused; \
     nothing was drawn";
/// A reference of another type.
const NOT_EDITABLE: &str =
    "a reference of a type the edit mode does not take is refused; nothing was drawn";
/// A reference whose read failed otherwise.
const UNREADABLE: &str = "a reference that could not be read is refused; nothing was drawn";
/// A call the ceiling refuses.
const CEILING: &str = "the run's cost ceiling cannot admit this call; nothing was sent or drawn";
/// A call the provider failed.
const PROVIDER_FAILED: &str = "the image model's provider failed; nothing was drawn";
/// A call whose answer held no image of a type the engine delivers.
const NO_IMAGE: &str =
    "the image model's provider returned no PNG, JPEG, GIF or WebP image; nothing was drawn";
/// A call after the session's last turn.
const AFTER_THE_TURN: &str = "a call after the task's last turn is refused; nothing was drawn";
/// A call once the task's stop was asked.
const AFTER_THE_STOP: &str = "a call after the task's stop was asked is refused; nothing was drawn";
/// A call in flight when the task's stop was asked: cut, its bill unknown.
const STOPPED: &str = "a call in flight when the task's stop was asked is cut; nothing was drawn";
/// A call whose image was drawn, its bill spent, and that the task's store refused: the task
/// fails.
const NOT_KEPT: &str = "the image was drawn and could not be kept with the task's images; the \
                        task fails";
/// A call the builtin refuses as written (`nika:image_generate` code 001), before its request.
const NOT_TAKEN: &str =
    "a call the image model cannot take as written is refused; nothing was drawn";
/// A call whose provider the run cannot reach (code 002: no key, no image plane), before its
/// request.
const UNAVAILABLE: &str =
    "the image model's provider is not available to this run; nothing was drawn";
/// The rule an ask about the tool after the seat's stop is refused by.
const REFUSED_AFTER_THE_STOP: &str = "an ask about the tool `images.draw` serves, after the \
     seat's stop was asked, is refused: nothing is granted once the stop is asked";
/// The builtin's codes for a call it refuses before any request: its arguments, and a provider
/// it cannot reach.
const ARGS_REFUSED: &str = "NIKA-BUILTIN-IMAGE_GENERATE-001";
const PROVIDER_UNAVAILABLE: &str = "NIKA-BUILTIN-IMAGE_GENERATE-002";

/// The builtin calls a draw makes (`nika:read` · `nika:image_generate`), through the verb's
/// invoke plane, so each is judged, witnessed and billed as an agent loop's tool call is.
pub(crate) trait DrawTools: Send + Sync {
    /// Run one builtin call.
    fn invoke(&self, call: InvokeInput) -> BuiltinCall<'_>;
}

impl<T> DrawTools for InvokeVerb<T>
where
    T: nika_kernel::runtime::tool_executor::ToolExecuteDyn,
{
    fn invoke(&self, call: InvokeInput) -> BuiltinCall<'_> {
        Box::pin(self.run(call))
    }
}

/// The ask's decision, for the client's beat (spec 02 §Harness images, *The permission*): one
/// `permit_checked` frame, `plane: tool`, `gate: nika:image_generate`, `decision: allow`, the
/// rule that serves the tool, and the call the ask named, so the seat's asked row joins it. No
/// path, no prompt, no bearer.
pub(super) fn allowed(tool_call_id: Option<String>) -> AgentEvent {
    AgentEvent::PermissionJudged {
        plane: "tool",
        gate: TOOL.to_owned(),
        decision: "allow",
        why: SERVES_THE_TOOL.to_owned(),
        tool_call_id,
    }
}

/// The refusal of an ask about the tool after the seat's stop, for the client's beat: the frame
/// [`allowed`] gives, `decision: deny`, the rule that refuses every ask once the stop is asked.
pub(super) fn refused(tool_call_id: Option<String>) -> AgentEvent {
    AgentEvent::PermissionJudged {
        plane: "tool",
        gate: TOOL.to_owned(),
        decision: "deny",
        why: REFUSED_AFTER_THE_STOP.to_owned(),
        tool_call_id,
    }
}

/// The failure a refusal of a call ends the task with, when it is one that does (spec 02
/// §Harness images): a call the run's cost cap cannot admit fails it `NIKA-AGENT-008`, with the
/// seat's text so far as its `partial_output`; a reference outside `permits.fs.read`
/// `NIKA-SEC-004`. Every other refusal is a tool error.
fn fails_the_task(rule: &str, said: &str) -> Option<VerbAgentError> {
    if rule == CEILING {
        return Some(VerbAgentError::DrawCostCapped {
            partial_output: said.to_owned(),
            spend: Box::default(),
        });
    }
    (rule == OUTSIDE_READ).then(|| VerbAgentError::SecurityBoundary {
        tool: READ.to_owned(),
        code: "NIKA-SEC-004".to_owned(),
        spend: Box::default(),
    })
}

/// The server for this attempt, and its desk, when the task declares `images.draw:`; `None`
/// otherwise. Refused before any session: a seat with an image channel of its own, or one the
/// engine serves no tool of its own (`NIKA-INFER-006`), a verb that runs no builtin, or a
/// server that could not start.
pub(super) fn open<'a>(
    seat: &HarnessSeat,
    input: &'a AgentInput,
    tools: Option<&'a dyn DrawTools>,
) -> Result<Option<(HarnessToolMount, DrawDesk<'a>)>, VerbAgentError> {
    let Some(draw) = (input.images.as_ref()).and_then(|images| images.draw.as_ref()) else {
        return Ok(None);
    };
    if let Some(channel) = seat.image_channel {
        return Err(VerbAgentError::DrawRoute {
            detail: format!(
                "this seat's application brings an image channel of its own ({}), and a seat \
                 keeps one image path: drop `images.draw`, or run the task on a seat without \
                 one (nothing was sent)",
                channel.describe()
            ),
        });
    }
    let Some(server) = seat.draw_server.as_ref() else {
        return Err(VerbAgentError::DrawRoute {
            detail: "the engine serves its image tool on the claude-code seat alone: run the \
                     task there, or drop `images.draw` (nothing was sent)"
                .to_owned(),
        });
    };
    let typed = input.requirement.is_some();
    let (Some(tools), Some((provider, name))) = (tools, draw.provider_model()) else {
        let reason = "this verb runs no builtin for the engine's image tool, or the draw names \
                      no model (nothing was sent)";
        let refused = HarnessError::Refused {
            reason: reason.to_owned(),
        };
        return Err(harness_err(refused, typed));
    };
    let EngineToolSession { mount, calls, .. } = server
        .open(&seat.cwd)
        .map_err(|error| harness_err(error, typed))?;
    let desk = DrawDesk {
        calls,
        draw,
        provider,
        name,
        input,
        tools,
        read_witness: seat.read_witness.clone(),
        allowance: MediaAllowance::new(input.cost_remaining_usd),
        first_prompt: first_prompt(input),
        answered: 0,
        sent: 0,
        recorded_bytes: 0,
        spent: Spend::default(),
        undrawn: Vec::new(),
        failed_code: None,
    };
    Ok(Some((mount, desk)))
}

/// The first prompt as the client sends it: the system prompt folded ahead of the task's text.
fn first_prompt(input: &AgentInput) -> String {
    let text = super::prompt_text(input);
    match &input.system {
        Some(system) => format!("{system}\n\n{text}"),
        None => text,
    }
}

/// One beat of the session's read: a call of the engine's tool, or the session's own.
#[allow(clippy::large_enum_variant)] // moved once per beat; a box would allocate every event
enum Beat {
    Draw(DrawCall),
    Harness(Option<Result<HarnessEvent, HarnessError>>),
}

/// One attempt's image tool: the server's calls, the declared draw, the builtin calls it
/// makes, the ceiling it meets, and what it counted and spent.
pub(super) struct DrawDesk<'a> {
    /// The server's calls; dropping them stops the server.
    calls: DrawCallStream,
    draw: &'a AgentDraw,
    provider: &'a str,
    name: &'a str,
    input: &'a AgentInput,
    tools: &'a dyn DrawTools,
    /// How a reference is read under a witness of its own, on a seat that says so.
    read_witness: Option<ReadWitness>,
    allowance: MediaAllowance,
    /// The first prompt the client sent, the one a call's prompt is judged against with the
    /// repair prompt, once sent.
    first_prompt: String,
    /// The calls answered: `n` of the next record's `nika-draw-<n>`.
    answered: u32,
    /// The calls whose request was sent, which `max:` bounds.
    sent: u8,
    /// The text bytes the attempt's records hold.
    recorded_bytes: usize,
    spent: Spend,
    /// Each call that drew nothing: its rule, and the builtin's code when its provider failed.
    undrawn: Vec<(&'static str, Option<String>)>,
    /// The builtin's code of the last call its provider failed, until `serve` keeps it.
    failed_code: Option<String>,
}

/// What the attempt's draws spent (C-D3): their priced USD, and why the rest is unknown.
#[derive(Debug, Default)]
struct Spend {
    usd: f64,
    priced: bool,
    unpriced: Vec<nika_types::cost::UnpricedReason>,
}

impl Spend {
    fn add(&mut self, spent: crate::CallSpend) {
        if let Some(usd) = spent.cost_usd {
            self.usd += usd;
            self.priced = true;
        }
        if let Some(reason) = spent.unpriced
            && !self.unpriced.contains(&reason)
        {
            self.unpriced.push(reason);
        }
    }
}

impl DrawDesk<'_> {
    /// `ran` with the attempt's draw spend: on its output, or on its failure.
    pub(super) fn charged(
        self,
        mut ran: Result<crate::harness_images::HarnessRun, VerbAgentError>,
    ) -> Result<crate::harness_images::HarnessRun, VerbAgentError> {
        if let Ok(run) = &mut ran {
            run.draws = undrawn_words(&self.undrawn);
        }
        let Spend {
            usd,
            priced,
            unpriced,
        } = self.spent;
        if !priced && unpriced.is_empty() {
            return ran;
        }
        let add = |cost: Option<f64>| {
            if priced {
                Some(cost.unwrap_or(0.0) + usd)
            } else {
                cost
            }
        };
        match ran {
            Ok(mut run) => {
                run.output.tools_cost_usd = add(run.output.tools_cost_usd);
                run.output.tools_unpriced.extend(unpriced);
                Ok(run)
            }
            Err(error) => {
                let mut spend = error.spend().cloned().unwrap_or_default();
                spend.tools_cost_usd = add(spend.tools_cost_usd);
                spend.tools_unpriced.extend(unpriced);
                Err(error.with_spend(spend))
            }
        }
    }

    /// One call: its record written, and its image or the rule that refused it. `repair` is
    /// the repair prompt, once sent; `refused`, the rule that refuses the call before anything
    /// is judged (after the last turn, after the stop).
    async fn serve(
        &mut self,
        request: &DrawRequest,
        repair: Option<&str>,
        refused: Option<&'static str>,
        observer: &dyn AgentObserver,
    ) -> Result<HarnessImage, &'static str> {
        self.answered = self.answered.saturating_add(1);
        let id = format!("nika-draw-{}", self.answered);
        let mut record = HarnessImageRequest::served(id.clone());
        let sent = std::iter::once(self.first_prompt.as_str()).chain(repair);
        record.set_prompt(&request.prompt, sent);
        let bytes = record.prompt().map_or(0, str::len);
        if self.recorded_bytes.saturating_add(bytes) > HarnessImageRequest::MAX_ATTEMPT_PROMPT_BYTES
        {
            record.withhold_prompt();
        } else {
            self.recorded_bytes = self.recorded_bytes.saturating_add(bytes);
        }
        record.set_references(request.references.clone());
        let sent_before = self.sent;
        let drawn = match refused {
            Some(rule) => Err(rule),
            None => self.drawn(&id, request, observer).await,
        };
        match &drawn {
            Ok(_) => record.set_status(ToolCallStatus::Completed),
            Err(rule) => self.undrawn.push((*rule, self.failed_code.take())),
        }
        // Whether its request went out: the record says so, and `max:` counts it.
        record.set_request_sent(self.sent > sent_before);
        observer.on_event(&AgentEvent::HarnessImageRequestObserved {
            request: Box::new(record),
        });
        let (bytes, mime_type) = drawn?;
        let mut image = HarnessImage::new(id);
        image.mime_type = Some(mime_type.to_owned());
        image.received_bytes = u64::try_from(bytes.len()).ok();
        image.sha256 = Some(format!("{:x}", sha2::Sha256::digest(&bytes)));
        image.data = Some(bytes);
        image.drawn_by = Some(self.draw.model.clone());
        Ok(image)
    }

    /// The call's image, its bytes and type, or the rule that refused it, in the module's order.
    async fn drawn(
        &mut self,
        id: &str,
        request: &DrawRequest,
        observer: &dyn AgentObserver,
    ) -> Result<(bytes::Bytes, &'static str), &'static str> {
        if self.sent >= self.draw.max {
            return Err(PAST_MAX);
        }
        let references = match &request.references {
            Some(judged) => Some(self.read(judged, observer).await?),
            None => None,
        };
        let args = self.args(request, references);
        let Ok(held) = self.allowance.admit(TOOL, &args) else {
            return Err(CEILING);
        };
        let unpriced = nika_check::analyzer::media_spend_unpriced(TOOL, &args);
        let mut call = InvokeInput::new(TOOL);
        call.args = args;
        call.call_id = Some(id.to_owned());
        call.timeout = Some(DRAW_TIMEOUT);
        call.engine_served = true;
        call.secrets = self.input.secrets.clone();
        // The attempt's slot, as the agent loop gives its calls: a call the attempt's drop cuts
        // is named on the task's terminal frame.
        call.stopped = Some((self.input.stopped.as_ref()).map_or_else(
            nika_verb_invoke::StoppedCallSlot::new,
            nika_verb_invoke::StoppedCallSlot::child,
        ));
        let call = self.tools.invoke(call);
        let Some(invoked) = until_stopped(call, self.input.seat_stop.as_ref()).await else {
            // Cut by the stop: its request may have reached the provider, so it counts against
            // `max:`, and a paid call's bill is unknown: its hold stays charged and the spend
            // names why it is unknown; a local or mock call spent nothing.
            self.sent = self.sent.saturating_add(1);
            self.allowance.settle(held, None, unpriced.is_some());
            self.spent.add(crate::CallSpend {
                cost_usd: None,
                unpriced,
                unread: unpriced.is_some(),
            });
            return Err(STOPPED);
        };
        let spent = crate::CallSpend::read(&invoked, unpriced, None);
        self.allowance.settle(held, spent.cost_usd, spent.unread);
        self.spent.add(spent);
        if let Err(error) = &invoked
            && let Some(rule) = refused_before_request(error)
        {
            return Err(rule);
        }
        // Its request went out: the call counts against `max:` from here, drawn or not.
        self.sent = self.sent.saturating_add(1);
        let output = invoked.map_err(|error| {
            self.failed_code = crate::reported_code(&error)
                .filter(|code| is_engine_code(code))
                .map(str::to_owned);
            PROVIDER_FAILED
        })?;
        drawn_image(output.structured.as_ref()).ok_or(NO_IMAGE)
    }

    /// The references a call names, read under the limits, each as base64 text; or the rule
    /// that refused one. A reference that is no session path refuses the call before any read.
    async fn read(
        &self,
        judged: &ImageReferences,
        observer: &dyn AgentObserver,
    ) -> Result<Vec<String>, &'static str> {
        if judged.outside() > 0 || judged.more() > 0 {
            return Err(NOT_SESSION_PATH);
        }
        let mut read = Vec::with_capacity(judged.listed().len());
        let mut total = 0_u64;
        for path in judged.listed() {
            let mut call = InvokeInput::new(READ);
            call.args = json!({"path": path, "binary": true, CONTAINED_READ_ARG: IMAGE_MAX_BYTES});
            let output = (self.witnessed(call, observer).await).map_err(|error| {
                // `nika:read` reports one boundary, the declared `permits.fs.read`
                // (`NIKA-SEC-004`); the network floor (`NIKA-SEC-005`) is none of a read's.
                match crate::security_boundary_code(&error) {
                    Some(_) => OUTSIDE_READ,
                    None => UNREADABLE,
                }
            })?;
            let value = output.structured.unwrap_or_default();
            if value.get("over").and_then(Value::as_bool) == Some(true) {
                return Err(PAST_LIMIT);
            }
            let text = value.get("bytes_base64").and_then(Value::as_str);
            let bytes = (text.and_then(|text| STANDARD.decode(text).ok())).ok_or(UNREADABLE)?;
            let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            total = total.saturating_add(size);
            if size > IMAGE_MAX_BYTES || total > VISION_MAX_TOTAL_BYTES {
                return Err(PAST_LIMIT);
            }
            // The `edit` mode takes PNG, JPEG and WebP: any other type, GIF included, refuses
            // the call before its request.
            let sniffed = ImageType::sniff(&bytes);
            if !matches!(
                sniffed,
                Some(ImageType::Png | ImageType::Jpeg | ImageType::Webp)
            ) {
                return Err(NOT_EDITABLE);
            }
            read.push(STANDARD.encode(&bytes));
        }
        Ok(read)
    }

    /// One reference read, its boundary's decisions journaled now, before the call's record:
    /// collected by a witness of the read's own on a seat that says how
    /// ([`super::HarnessSeat::witnessing_reads`]), else left to the attempt's witness.
    async fn witnessed(
        &self,
        call: InvokeInput,
        observer: &dyn AgentObserver,
    ) -> Result<InvokeOutput, VerbInvokeError> {
        let Some(scope) = &self.read_witness else {
            return self.tools.invoke(call).await;
        };
        let witness = Arc::new(nika_cap::PermitWitness::new());
        let read = scope(Arc::clone(&witness), self.tools.invoke(call)).await;
        for decision in witness.take() {
            observer.on_event(&AgentEvent::PermissionJudged {
                plane: decision.plane,
                gate: decision.gate,
                decision: decision.decision,
                why: decision.why,
                tool_call_id: None,
            });
        }
        read
    }

    /// The builtin's arguments for one call: `n: 1` on the declared model, the call's prompt
    /// and size, the engine's own argument with the references read, and the longest deadline.
    fn args(&self, request: &DrawRequest, references: Option<Vec<String>>) -> Value {
        let served = match references {
            Some(references) => json!({"references": references}),
            None => json!({}),
        };
        let mut args = json!({
            "provider": self.provider,
            "model": self.name,
            "prompt": request.prompt,
            "n": 1,
            "timeout_ms": u64::try_from(DRAW_TIMEOUT.as_millis()).unwrap_or(600_000),
            ENGINE_DRAW_ARG: served,
        });
        if let (Some(size), Some(fields)) = (&request.size, args.as_object_mut()) {
            fields.insert("size".to_owned(), json!(size));
        }
        args
    }
}

/// Why the attempt's calls drew nothing, in the engine's own words: each distinct rule once,
/// with how many calls it answered and the builtin's codes for a provider's failure, the
/// rules joined by ` · ` since a rule holds `;`; `None` when every call drew or none was made.
fn undrawn_words(undrawn: &[(&'static str, Option<String>)]) -> Option<String> {
    let mut rules: Vec<(&'static str, usize, Vec<&str>)> = Vec::new();
    for &(rule, ref code) in undrawn {
        if !rules.iter().any(|&(seen, ..)| seen == rule) {
            rules.push((rule, 0, Vec::new()));
        }
        if let Some((_, count, codes)) = rules.iter_mut().find(|(seen, ..)| *seen == rule) {
            *count = count.saturating_add(1);
            if let Some(code) = code.as_deref()
                && !codes.contains(&code)
            {
                codes.push(code);
            }
        }
    }
    if rules.is_empty() {
        return None;
    }
    let told: Vec<String> = (rules.iter())
        .map(|(rule, count, codes)| {
            let codes = if codes.is_empty() {
                String::new()
            } else {
                format!(" ({})", codes.join(", "))
            };
            format!("{count} call(s): {rule}{codes}")
        })
        .collect();
    Some(format!(
        "the engine's image tool drew nothing for {}",
        told.join(" · ")
    ))
}

/// Whether `code` is an engine code (`NIKA-` and upper-case letters, digits, `-` and `_`), the
/// only text of a failed call that reaches the task's failure.
fn is_engine_code(code: &str) -> bool {
    code.starts_with("NIKA-")
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The first image of the builtin's value, its bytes and the type read from them; `None` when
/// it holds none of a type the engine delivers.
fn drawn_image(value: Option<&Value>) -> Option<(bytes::Bytes, &'static str)> {
    let text = value?
        .get("images")?
        .get(0)?
        .get("bytes_base64")?
        .as_str()?;
    let bytes = STANDARD.decode(text).ok()?;
    let mime_type = ImageType::sniff(&bytes)?.mime();
    Some((bytes.into(), mime_type))
}

/// The rule for a call the builtin refused before any request: its arguments as written, or a
/// provider the run cannot reach; `None` for any other failure, one after its request.
fn refused_before_request(error: &VerbInvokeError) -> Option<&'static str> {
    match crate::reported_code(error)? {
        ARGS_REFUSED => Some(NOT_TAKEN),
        PROVIDER_UNAVAILABLE => Some(UNAVAILABLE),
        _ => None,
    }
}

/// `call`'s outcome, or `None` once the task's `stop` is asked first: the call is then dropped,
/// which cuts its request.
async fn until_stopped(
    mut call: BuiltinCall<'_>,
    stop: Option<&nika_kernel::ai::harness::HarnessStop>,
) -> Option<Result<InvokeOutput, VerbInvokeError>> {
    let Some(stop) = stop else {
        return Some(call.await);
    };
    let mut asked = std::pin::pin!(stop.requested());
    std::future::poll_fn(|cx| {
        if let Poll::Ready(invoked) = call.as_mut().poll(cx) {
            return Poll::Ready(Some(invoked));
        }
        asked.as_mut().poll(cx).map(|()| None)
    })
    .await
}

impl Session<'_> {
    /// The session's next beat, on the way each call of the engine's tool that waits served, in
    /// the order the calls arrive, and each decision the client took on an ask about the tool
    /// journaled ([`allowed`], [`refused`]).
    pub(super) async fn next_event(
        &mut self,
        stream: &mut HarnessEventStream,
        observer: &dyn AgentObserver,
    ) -> Result<Option<Result<HarnessEvent, HarnessError>>, VerbAgentError> {
        loop {
            match self.next_beat(stream).await {
                Beat::Draw(call) => self.draw(call, observer).await?,
                Beat::Harness(Some(Ok(HarnessEvent::EngineToolAllowed {
                    tool_call_id, ..
                }))) => {
                    observer.on_event(&allowed(tool_call_id));
                }
                Beat::Harness(Some(Ok(HarnessEvent::EngineToolRefused {
                    tool_call_id, ..
                }))) => {
                    observer.on_event(&refused(tool_call_id));
                }
                Beat::Harness(next) => return Ok(next),
            }
        }
    }

    /// The session's next beat, or a call of the engine's tool when none is ready. Biased to
    /// the session: the asks and updates it already sent are read first, so an ask's decision
    /// is journaled before the record of the call it allowed (fixture 043's order: decision,
    /// record, observation, row).
    async fn next_beat(&mut self, stream: &mut HarnessEventStream) -> Beat {
        let draw = &mut self.draw;
        std::future::poll_fn(|cx| {
            if let Poll::Ready(next) = stream.as_mut().poll_next(cx) {
                return Poll::Ready(Beat::Harness(next));
            }
            if let Some(desk) = draw.as_mut()
                && let Poll::Ready(Some(call)) = desk.calls.as_mut().poll_next(cx)
            {
                return Poll::Ready(Beat::Draw(call));
            }
            Poll::Pending
        })
        .await
    }

    /// One call of the engine's tool, served and answered: an image drawn is stored and kept
    /// for the task's `images`, in delivery order, before the answer names its index there.
    async fn draw(
        &mut self,
        call: DrawCall,
        observer: &dyn AgentObserver,
    ) -> Result<(), VerbAgentError> {
        let DrawCall { request, reply, .. } = call;
        let refused = if self.closing {
            Some(AFTER_THE_TURN)
        } else {
            // A call of the tool during a turn is a beat only a prompted turn sends.
            self.spent.prompted();
            crate::harness_stop::asked(self.input).then_some(AFTER_THE_STOP)
        };
        let repair = self.repair.sent_prompt().map(str::to_owned);
        let served = match self.draw.as_mut() {
            Some(desk) => (desk.serve(&request, repair.as_deref(), refused, observer)).await,
            None => Err(AFTER_THE_TURN),
        };
        let answer = match served {
            Err(rule) => {
                // A cost cap and a security boundary are no negotiation material: the task
                // fails, and the seat hears only that the call was not served (its lane drops
                // unanswered), never the cap or the boundary.
                if let Some(failure) = fails_the_task(rule, &self.said) {
                    return Err(failure);
                }
                DrawAnswer::Refused {
                    text: rule.to_owned(),
                }
            }
            Ok(image) => {
                let bytes = image.data.clone().unwrap_or_default();
                let mime_type = image.mime_type.clone().unwrap_or_default();
                let index = self.received.len();
                // A store that refuses the bytes fails the task; the seat is told the image was
                // drawn and not kept, since its bill is spent.
                if let Err(error) = self.image(image, observer).await {
                    reply.answer(DrawAnswer::Refused {
                        text: NOT_KEPT.to_owned(),
                    });
                    return Err(error);
                }
                DrawAnswer::Image {
                    bytes,
                    mime_type,
                    text: format!("The image is image {index} of the task's images."),
                }
            }
        };
        reply.answer(answer);
        Ok(())
    }
}
