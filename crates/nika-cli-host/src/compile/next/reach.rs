// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The models this machine can read a sentence with, asked under one short bound: which keys
//! are set, which agent seats are signed in, and which model servers answer at an address of
//! this machine. The door reads no key value and itself sends nothing off the machine (a seat's
//! sign-in command is its own program), and it waits for nothing past the bound: a seat that did
//! not answer is said not checked, never signed out.

use nika_check::{EndpointLocus, ModelEndpoint, SeatRef};
use nika_display::vocab::stated_usd;
use nika_onboard::compile::seat::stronger_model;
use nika_providers::SeatFact;
use nika_providers::authoring::authoring_host;
use nika_providers::model_choice::{ModelInventory, ModelRole};
use nika_providers::probe::{ExecutionLocus, ProviderProbe};
use nika_providers::resolve_access::{default_rank, picked_by_default};
use nika_types::access::{AccessClass, HarnessRuntime};

/// What is said of a price the catalogue does not hold.
const NO_PRICE: &str = "price not known here";

/// The most a seat's sign-in command is waited for. Every seat is asked at once, beside the model
/// servers of this machine (one second at most), so the wait is the slowest answer's alone.
/// Claude Code's own check was measured at 0.99 to 1.31 s.
#[cfg(feature = "access-harness")]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

/// What this machine can answer with today.
#[derive(Default)]
pub(in crate::compile) struct Reach {
    pub(super) probes: Vec<ProviderProbe>,
    /// The agent seats. `adapter_present` is said of what authoring starts: the seat's ACP
    /// speaker, or for Codex its own program.
    pub(super) seats: Vec<SeatFact>,
    /// The seats whose sign-in is unknown, each with how it is said (`not checked in time (3 s)`).
    pub(super) unchecked: Vec<(String, String)>,
}

/// A model that can read a sentence here, and who answers and pays for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reader {
    pub(super) model: String,
    pub(super) who: String,
}

/// The model a workflow would run on, and the seat its calls go through when it has one.
pub(super) struct Runtime {
    pub(super) model: String,
    pub(super) seat: Option<String>,
}

/// This machine, asked: the sign-in of its seats and the servers at its own addresses, at once.
pub(in crate::compile) fn ask(mut probes: Vec<ProviderProbe>) -> Reach {
    let (seats, unchecked) = std::thread::scope(|scope| {
        let seats = scope.spawn(seats);
        crate::probe::local_models::collect_here(&mut probes);
        seats.join().unwrap_or_default()
    });
    Reach {
        probes,
        seats,
        unchecked,
    }
}

#[cfg(feature = "access-harness")]
fn seats() -> (Vec<SeatFact>, Vec<(String, String)>) {
    let rows = nika_harness::registry().unwrap_or_default();
    let mut unchecked = Vec::new();
    let seats = (nika_harness::presence_facts_within(rows, PATIENCE).into_iter())
        .map(|fact| {
            let said = match fact.login {
                Some(nika_harness::LoginCheck::Unanswered { within }) => {
                    Some(format!("not checked in time ({} s)", within.as_secs()))
                }
                login => (login.and_then(nika_harness::LoginCheck::unknown_words))
                    .map(|why| not_checked(&why)),
            };
            if let Some(said) = said {
                unchecked.push((fact.id.clone(), said));
            }
            // `nika_harness::compile_seat` starts Codex natively, every other seat through ACP.
            let starts = fact.acp_present || (fact.id == "codex" && fact.product_present);
            SeatFact::new(
                fact.id,
                fact.serves,
                fact.product_present,
                starts,
                fact.configured,
            )
        })
        .collect();
    (seats, unchecked)
}

#[cfg(not(feature = "access-harness"))]
fn seats() -> (Vec<SeatFact>, Vec<(String, String)>) {
    (Vec::new(), Vec::new())
}

/// Whether a run can answer an `infer:` step through the seat `id`, which is not what authoring
/// asks of it: judged from the adapter's row, nothing is started.
#[cfg(feature = "access-harness")]
fn infers(id: &str) -> bool {
    nika_harness::meet_infer_grade(id, nika_harness::StructuredOutputGrade::JsonSchema).is_ok()
}

#[cfg(not(feature = "access-harness"))]
fn infers(_id: &str) -> bool {
    false
}

impl Reach {
    /// Every model that can read a sentence here, the one to propose first.
    pub(super) fn readers(&self) -> Vec<Reader> {
        self.models(|seat| seat.adapter_present)
    }

    /// The models ready here: a signed-in seat that `starts` (in the order every default reads),
    /// a model server of this machine, a key that is set, then a model a local server passes on
    /// to its own cloud.
    fn models(&self, starts: fn(&SeatFact) -> bool) -> Vec<Reader> {
        let mut seats: Vec<&SeatFact> = (self.seats.iter())
            .filter(|seat| seat.signed_in && starts(seat) && self.doubt(seat).is_none())
            .collect();
        seats.sort_by_key(|seat| default_rank(&seat.id));
        let keys = (self.probes.iter())
            .filter(|probe| {
                probe.readiness.configured && probe.readiness.access == AccessClass::Api
            })
            .filter_map(|probe| self.keyed(probe));
        let (here, away): (Vec<_>, Vec<_>) =
            (self.served().into_iter()).partition(|reader| runs_here(&reader.model));
        (seats.into_iter().filter_map(seated))
            .chain(here)
            .chain(keys)
            .chain(away)
            .collect()
    }

    fn keyed(&self, probe: &ProviderProbe) -> Option<Reader> {
        let var = probe.key_vars.first().unwrap_or(&probe.fix_var);
        let model = self.strongest(&probe.id)?;
        Some(Reader {
            who: format!("billed to your {var} · {}", list_price(&model)),
            model,
        })
    }

    /// One model of each server that answered at an address of this machine: the provider's
    /// default when it lists it, else the first it lists that writes text and runs here. A server
    /// that lists none is said by [`Self::unready`].
    fn served(&self) -> Vec<Reader> {
        let mut seen: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        for probe in self.probes.iter().filter(|probe| answers_here(probe)) {
            // Two providers can share one default port: one server is one reader.
            if seen.contains(&probe.endpoint.as_str()) {
                continue;
            }
            let default = nika_catalog::find_provider(&probe.id).map(|row| row.default_model);
            let mut names: Vec<String> = (listed(probe).iter())
                .map(|name| format!("{}/{name}", probe.id))
                .filter(|model| writes(model))
                .collect();
            names.sort_by_key(|model| {
                let is_default = model.split_once('/').map(|(_, name)| name) == default;
                (!runs_here(model), !is_default)
            });
            let Some(model) = names.into_iter().next() else {
                continue;
            };
            seen.push(&probe.endpoint);
            let address = authoring_host(&probe.endpoint).unwrap_or_default();
            let who = if runs_here(&model) {
                format!("served at {address} on this machine")
            } else {
                format!("served at {address}, which passes it on to its own cloud")
            };
            out.push(Reader { model, who });
        }
        out
    }

    /// The strongest model this key serves that the catalogue still offers: the vendor's own
    /// claim, else the authoring table's, else the provider's default. A gateway put in the
    /// provider's place offers none: what it serves is unknown.
    fn strongest(&self, id: &str) -> Option<String> {
        let row = nika_catalog::find_provider(id)?;
        let own = |name: &str| format!("{}/{name}", row.id);
        let default = own(row.default_model);
        let claimed = match row.strongest_or_default() {
            (name, true) => Some(own(name)),
            (_, false) => stronger_model(&default).map(str::to_owned),
        };
        [claimed, Some(default)]
            .into_iter()
            .flatten()
            .find(|name| self.offered(name))
    }

    /// Whether `model` can be called here as named: a key set at its provider's own endpoint, or
    /// a server of this machine that lists it.
    fn offered(&self, model: &str) -> bool {
        let models = ModelInventory::from_probes(&self.probes);
        (models.offers(ModelRole::Author).iter())
            .any(|offer| offer.model == model && offer.route.configured)
    }

    /// How a sign-in nobody can vouch for is said: its login command did not answer, or its sign-in
    /// file does not say whether the service still serves the account (Gemini CLI).
    fn doubt(&self, seat: &SeatFact) -> Option<String> {
        let unread = self.unchecked.iter().find(|(id, _)| *id == seat.id);
        let unjudged = HarnessRuntime::lookup(&seat.id)
            .and_then(|runtime| runtime.sign_in_unjudged)
            .filter(|_| seat.signed_in);
        (unread.map(|(_, said)| said.clone())).or_else(|| unjudged.map(not_checked))
    }

    /// What is here and is not ready, one line each: an agent application whose ACP speaker is
    /// missing, with its install line; a seat whose sign-in was not checked; a model server of this
    /// machine that lists no model that writes; one the person put at an address that is not
    /// loopback, which nothing asked. The seat `proposed` is said already.
    pub(super) fn unready(&self, proposed: Option<&str>) -> Vec<String> {
        let mut lines = Vec::new();
        for seat in &self.seats {
            let Some(runtime) = HarnessRuntime::lookup(&seat.id) else {
                continue;
            };
            let model = format!("{}/default", seat.id);
            let doubt = self.doubt(seat);
            if !seat.adapter_present {
                if seat.product_present && (seat.signed_in || doubt.is_some()) {
                    lines.push(runtime.acp_missing());
                }
            } else if let Some(said) = doubt.filter(|_| proposed != Some(model.as_str())) {
                lines.push(format!(
                    "{} is installed and its sign-in was {said}: --authoring-model {model} uses it.",
                    runtime.display
                ));
            }
        }
        for probe in &self.probes {
            let away = matches!(
                probe.readiness.execution_locus,
                ExecutionLocus::Lan | ExecutionLocus::Remote
            );
            if probe.readiness.access == AccessClass::Local && away {
                let address = authoring_host(&probe.endpoint).unwrap_or_default();
                lines.push(format!(
                    "Your {} server at {address} was not asked (that is no loopback address): name its model with --authoring-model {}/<model>.",
                    probe.id, probe.id
                ));
            } else if answers_here(probe)
                && !(listed(probe).iter()).any(|name| writes(&format!("{}/{name}", probe.id)))
            {
                let address = authoring_host(&probe.endpoint).unwrap_or_default();
                let first = listed(probe).first().map_or("", String::as_str);
                lines.push(format!(
                    "Your {} server at {address} lists only models that write no text ({first}): none can read a sentence.",
                    probe.id
                ));
            }
        }
        lines
    }

    /// A seat that is installed whole and whose sign-in was not checked: proposed when nothing
    /// surer is here.
    pub(super) fn unsure(&self) -> Option<Reader> {
        (self.seats.iter())
            .filter(|seat| seat.adapter_present)
            .find_map(|seat| {
                let said = self.doubt(seat)?;
                let mut reader = seated(seat)?;
                reader.who = format!("{}; its sign-in was {said}", reader.who);
                Some(reader)
            })
    }

    /// The model proposed to run a workflow when the command's own cannot be: the default of the
    /// provider that would answer first here, whose steps summarize, classify or draft; its
    /// strongest is for reading.
    pub(super) fn runner(&self) -> Option<Runtime> {
        let models = self.models(|seat| seat.product_present && infers(&seat.id));
        let first = models.into_iter().next()?.model;
        let default = (first.split_once('/'))
            .and_then(|(id, _)| nika_catalog::find_provider(id))
            .map(|row| format!("{}/{}", row.id, row.default_model))
            .filter(|default| self.offered(default));
        self.runtime(&default.unwrap_or(first))
    }

    /// The model a workflow can run on for the authoring model `author`: itself, or for an agent
    /// seat (`claude-code/default`, no `model:` a file can name) the model of the provider it
    /// serves, its default when the seat names none. Its calls go through that seat, unless the
    /// provider's key is set: a run takes a key before a seat nobody named. A provider's own model
    /// with no key goes through the seat that serves it. `None` for a seat that writes a workflow
    /// and answers no `infer:` step of a run, with no key either.
    pub(super) fn runtime(&self, author: &str) -> Option<Runtime> {
        let (id, name) = author.split_once('/')?;
        let Some(harness) = HarnessRuntime::lookup(id) else {
            return Some(Runtime {
                model: author.to_owned(),
                seat: self.through(id, false).map(str::to_owned),
            });
        };
        let seat = self.seats.iter().find(|seat| seat.id == harness.id)?;
        let row = nika_catalog::find_provider(seat.serves.first()?)?;
        let named = (row.models.iter()).find(|m| m.id == name || m.model == name);
        let model = named.map_or(row.default_model, |m| m.model);
        let keyed = (self.probes.iter()).any(|probe| probe.id == row.id && probe.key_present);
        (keyed || infers(harness.id)).then(|| Runtime {
            model: format!("{}/{model}", row.id),
            seat: (!keyed).then(|| harness.id.to_owned()),
        })
    }

    /// The seat a run's calls to `provider` go through: with no key set, the agent application
    /// signed in here that serves it, the first by name as a run picks. A sign-in nobody could check
    /// counts, since a run has no other route. `agent` is a task's loop, which a seat that answers no
    /// `infer:` step still drives.
    fn through(&self, provider: &str, agent: bool) -> Option<&str> {
        let provider = nika_providers::canonical_provider(provider);
        if keyed(&self.probes, provider) {
            return None;
        }
        let ready = |seat: &&SeatFact| {
            seat.signed_in || self.unchecked.iter().any(|(id, _)| *id == seat.id)
        };
        (self.seats.iter())
            .filter(ready)
            .filter(|seat| agent || infers(&seat.id))
            .filter(|seat| seat.serves.iter().any(|served| served == provider))
            .map(|seat| seat.id.as_str())
            .min()
    }

    /// Where the task data of `call` goes when this machine runs it, in the words `nika check`
    /// prints, and whether it stays here: through the seat the run takes, whose terms are never the
    /// provider's own, to the address the person put in the provider's place, or to the provider.
    pub(super) fn journey(&self, call: &ModelEndpoint, agent: bool) -> (String, bool) {
        if let Some(seat) = self.through(&call.provider, agent) {
            let mut call = call.clone();
            call.seat = Some(SeatRef::new(Some(seat.to_owned())));
            return (nika_display::journey_words(&call, None), false);
        }
        let moved = moved(&self.probes, &call.provider);
        let here = moved.is_none() && call.locus == EndpointLocus::Local;
        (nika_display::journey_words(call, moved.as_deref()), here)
    }

    /// Where the task data of a run on `runtime` goes, in the words `nika check` prints, then
    /// what its calls cost: an endpoint of the person's own has terms no catalogue states.
    pub(super) fn terms(&self, runtime: &Runtime) -> (String, String) {
        let mut endpoint = ModelEndpoint::resolved(String::new(), runtime.model.clone());
        if let Some(seat) = &runtime.seat {
            endpoint.seat = Some(SeatRef::new(Some(seat.clone())));
            return (
                nika_display::journey_words(&endpoint, None),
                NO_PRICE.to_owned(),
            );
        }
        let moved = moved(&self.probes, &endpoint.provider);
        let price = match (&moved, endpoint.locus) {
            (None, EndpointLocus::Local) => "no price: your machine runs it".to_owned(),
            (None, EndpointLocus::Cloud) => list_price(&runtime.model),
            _ => NO_PRICE.to_owned(),
        };
        (
            nika_display::journey_words(&endpoint, moved.as_deref()),
            price,
        )
    }
}

fn not_checked(why: &str) -> String {
    format!("not checked ({why})")
}

/// The seat as a reader. One that serves no provider a file can name (Antigravity), or that no
/// default picks (`OpenCode`), is reached by its own name alone: it is not proposed.
fn seated(seat: &SeatFact) -> Option<Reader> {
    let runtime = HarnessRuntime::lookup(&seat.id).filter(|_| picked_by_default(&seat.id))?;
    (seat.serves.iter())
        .any(|provider| nika_catalog::find_provider(provider).is_some())
        .then(|| Reader {
            model: format!("{}/default", seat.id),
            who: format!(
                "through your {} sign-in, whose plan or key pays",
                runtime.display
            ),
        })
}

/// Whether a call to `provider` can be sent as this machine is set: its key is there, or it needs
/// none.
pub(super) fn keyed(probes: &[ProviderProbe], provider: &str) -> bool {
    let provider = nika_providers::canonical_provider(provider);
    (probes.iter()).any(|probe| probe.id == provider && probe.readiness.configured)
}

/// What the name of a model that writes no text holds or opens with: the embedding models of
/// Ollama's library (its page of them, read on 2026-12-22; `laya` only decides) and the families of
/// embedding and ranking models other servers list. A server's list says a name and nothing more.
const WRITES_NOTHING: ([&str; 3], [&str; 6]) = (
    ["embed", "minilm", "rerank"],
    [
        "bge-",
        "e5-",
        "gte-",
        "multilingual-e5",
        "paraphrase-",
        "laya",
    ],
);

/// Whether `model` (`<provider>/<name>`) answers a prompt with text, as far as its name says.
fn writes(model: &str) -> bool {
    let name = model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase();
    let (within, opens) = WRITES_NOTHING;
    nika_catalog::model_interface(model).is_generative()
        && !within.iter().any(|part| name.contains(part))
        && !opens.iter().any(|family| name.starts_with(family))
}

/// Whether `model` is one this machine computes itself, by the check's own reading of its name.
fn runs_here(model: &str) -> bool {
    ModelEndpoint::resolved(String::new(), model.to_owned()).locus == EndpointLocus::Local
}

/// The address a run dials for `provider` when the person put their own endpoint in its place;
/// empty when it cannot be read. `localhost` and `127.0.0.1` name one place.
pub(super) fn moved(probes: &[ProviderProbe], provider: &str) -> Option<String> {
    let provider = nika_providers::canonical_provider(provider);
    let probe = probes.iter().find(|probe| probe.id == provider)?;
    let own = (nika_providers::profile::seed().into_iter()).find(|row| row.id == provider)?;
    let place = |url: &str| {
        let address = authoring_host(url).unwrap_or_default();
        match address.strip_prefix("localhost") {
            Some(port) => format!("127.0.0.1{port}"),
            None => address,
        }
    };
    (place(&probe.endpoint) != place(own.base_url))
        .then(|| authoring_host(&probe.endpoint).unwrap_or_default())
}

/// Whether a model server answered at an address of this machine with a list of its models.
fn answers_here(probe: &ProviderProbe) -> bool {
    probe.readiness.access == AccessClass::Local
        && probe.readiness.execution_locus == ExecutionLocus::Loopback
        && !listed(probe).is_empty()
}

fn listed(probe: &ProviderProbe) -> &[String] {
    (probe.readiness.model_listing.as_ref())
        .filter(|listing| listing.protocol_compatible == Some(true))
        .map_or(&[], |listing| &listing.models)
}

/// The catalogue's list price of `model`, or that it holds none.
pub(super) fn list_price(model: &str) -> String {
    nika_catalog::find_pricing_for(model).map_or_else(
        || NO_PRICE.to_owned(),
        |price| {
            format!(
                "${} in, ${} out per million tokens, list price",
                stated_usd(price.input_per_million),
                stated_usd(price.output_per_million)
            )
        },
    )
}
