// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The values a run knows before its first task (#2424): its bound inputs and its constants, and
//! through them the inputs of the children it calls. A `when:` that reads nothing else is
//! decided before anything starts, by the evaluation the run itself applies, so a child the
//! person's inputs rule out is never read as one the run reaches.

use std::collections::BTreeMap;

use nika_dataflow::expr::{self, Scope};
use nika_dataflow::{TaskRecord, ValueBound};
use nika_schema::expression::{NamespaceRef, expr_refs, scan_templates};
use nika_schema::raw::{RawTask, RawWorkflow};
use nika_schema::types::{VarDecl, WhenGate};
use serde_json::Value;

/// The most bytes of compact JSON one known value may hold. A gate reads a seat's name or a flag:
/// a value past it is not kept, and whatever reads it stays undecided, which keeps a child on the
/// main path. It is also the bound every rendering here builds under, so an argument that repeats
/// an input through nested calls never grows past it.
pub const MAX_KNOWN_BYTES: usize = 1024;

/// The envelope's value view (the four-authority family · C2): `inputs`
/// defaults (operator `--var` overrides win — F4 · they also give a
/// `required: true` input without a default its value) + `config` declared
/// fallbacks + `const` constants + the workflow name.
#[derive(Debug, Clone, Default)]
pub struct EnvelopeValues {
    /// `inputs.<name>` — typed input defaults + the operator overrides.
    pub inputs: BTreeMap<String, Value>,
    /// `const.<name>` — the author-fixed constants.
    pub consts: BTreeMap<String, Value>,
    /// The workflow id (the run's display + ledger name).
    pub workflow_name: String,
}

/// Resolve the envelope's value authorities from the parsed workflow.
#[must_use]
pub fn envelope_values(wf: &RawWorkflow, overrides: &BTreeMap<String, Value>) -> EnvelopeValues {
    // A declaration's static value: a bare literal (const) or a typed
    // `default:` (inputs · config).
    fn declared_value(decl: &VarDecl) -> Option<Value> {
        match decl {
            VarDecl::Untyped(v) => Some(v.clone()),
            VarDecl::Typed { default, .. } => default.clone(),
        }
    }
    let mut inputs: BTreeMap<String, Value> = wf
        .inputs
        .iter()
        .filter_map(|(key, decl)| Some((key.value.clone(), declared_value(decl)?)))
        .collect();
    inputs.extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
    let consts = wf
        .consts
        .iter()
        .filter_map(|(key, decl)| Some((key.value.clone(), declared_value(decl)?)))
        .collect();
    let workflow_name = wf
        .workflow
        .as_ref()
        .map_or_else(|| "workflow".to_owned(), |w| w.value.clone());
    EnvelopeValues {
        inputs,
        consts,
        workflow_name,
    }
}

/// What is known of one workflow's inputs and constants. A value nobody knows yet is absent, and
/// whatever reads it stays undecided.
#[derive(Debug, Clone, Default)]
pub struct KnownValues {
    inputs: BTreeMap<String, Value>,
    consts: BTreeMap<String, Value>,
}

impl KnownValues {
    /// What the file alone says: its constants. An input keeps no value, its default included,
    /// since the run may bind another.
    #[must_use]
    pub fn of_file(wf: &RawWorkflow) -> Self {
        Self {
            inputs: BTreeMap::new(),
            consts: small(envelope_values(wf, &BTreeMap::new()).consts),
        }
    }

    /// What a run of `wf` binds: its declared defaults under the `bound` inputs.
    #[must_use]
    pub fn of_run(wf: &RawWorkflow, bound: &BTreeMap<String, Value>) -> Self {
        let values = envelope_values(wf, bound);
        Self {
            inputs: small(values.inputs),
            consts: small(values.consts),
        }
    }

    /// What a call of `child` with `args` binds, as far as this workflow's own values say. An
    /// argument that reads anything else (an output, a loop item) leaves its input unknown.
    #[must_use]
    pub fn of_call(&self, child: &RawWorkflow, args: Option<&Value>) -> Self {
        let mut known = Self::of_run(child, &BTreeMap::new());
        let Some(Value::Object(args)) = args else {
            if args.is_some() {
                known.inputs.clear();
            }
            return known;
        };
        for (key, arg) in args {
            match self.value(arg) {
                Some(value) => known.inputs.insert(key.clone(), value),
                None => known.inputs.remove(key),
            };
        }
        known
    }

    /// Whether the `when:` of `task` opens, when it reads nothing but known inputs and constants,
    /// directly or through `with:`. `None`: no `when:`, or one nobody can decide yet.
    #[must_use]
    pub fn gate(&self, task: &RawTask) -> Option<bool> {
        let src = match &task.when.as_ref()?.value {
            WhenGate::Literal(open) => return Some(*open),
            WhenGate::Expr(src) => src,
        };
        let refs = refs_of(&Value::String(src.clone()))?;
        let mut with = BTreeMap::new();
        for reference in &refs {
            match reference {
                NamespaceRef::Inputs(_) | NamespaceRef::Const(_) => {}
                NamespaceRef::With(key) => {
                    let (_, bound) = task.with.iter().find(|(k, _)| k.value == *key)?;
                    with.insert(key.clone(), self.value(&bound.value)?);
                }
                _ => return None,
            }
        }
        if refs.is_empty() {
            return None;
        }
        let (records, bound) = (BTreeMap::new(), bounded());
        let scope = self.scope(&records, &bound);
        expr::eval_when(src, &scope.with_task_context(Some(&with), None, None, None)).ok()
    }

    /// `value` rendered, when every reference in it is a known input or a constant.
    ///
    /// What it can build is bounded before anything is built (its text plus every value each
    /// reference brings, each time it brings it), the rendering itself runs under the same bound,
    /// and its result is measured again: past [`MAX_KNOWN_BYTES`] the value is unknown.
    fn value(&self, value: &Value) -> Option<Value> {
        let mut most = size(value)?;
        for reference in refs_of(value)? {
            let brought = match &reference {
                NamespaceRef::Inputs(key) => self.inputs.get(key),
                NamespaceRef::Const(key) => self.consts.get(key),
                _ => None,
            }?;
            most = most.saturating_add(size(brought)?);
            if most > MAX_KNOWN_BYTES {
                return None;
            }
        }
        let (records, bound) = (BTreeMap::new(), bounded());
        let built = expr::render_json(value, &self.scope(&records, &bound)).ok()?;
        size(&built).map(|_| built)
    }

    fn scope<'a>(
        &'a self,
        records: &'a BTreeMap<String, TaskRecord>,
        bound: &'a ValueBound,
    ) -> Scope<'a> {
        static NO_SECRETS: BTreeMap<String, Value> = BTreeMap::new();
        Scope::workflow_with_value_authorities(records, &self.inputs, &self.consts, &NO_SECRETS)
            .with_value_bound(Some(bound))
    }

    /// A digest of the known inputs, 64 hex characters whatever their size: a walk keys a visit
    /// on it, since the same file called with other values is another visit.
    #[must_use]
    pub fn key(&self) -> String {
        let mut text = String::new();
        for (key, value) in &self.inputs {
            text.push_str(key);
            text.push('\0');
            text.push_str(&value.to_string());
            text.push('\0');
        }
        nika_event::source_id::sha256_hex(text.as_bytes())
    }
}

/// The bound every rendering here builds under.
fn bounded() -> ValueBound {
    ValueBound::new(u64::try_from(MAX_KNOWN_BYTES).unwrap_or(u64::MAX))
}

/// `values` without those past [`MAX_KNOWN_BYTES`]: those stay unknown.
fn small(mut values: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    values.retain(|_, value| size(value).is_some());
    values
}

/// The compact JSON size of `value`, `None` past [`MAX_KNOWN_BYTES`]: the count stops there, so a
/// large value costs no more to measure than a small one.
fn size(value: &Value) -> Option<usize> {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            if self.0 > MAX_KNOWN_BYTES {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value)
        .ok()
        .map(|()| count.0)
}

/// Every reference of `value`'s templates, through nested values; `None` when one does not scan.
#[must_use]
pub fn refs_of(value: &Value) -> Option<Vec<NamespaceRef>> {
    match value {
        Value::String(text) => Some(
            (scan_templates(text).ok()?.iter())
                .flat_map(|island| expr_refs(&island.expr))
                .collect(),
        ),
        Value::Array(items) => items
            .iter()
            .map(refs_of)
            .collect::<Option<Vec<_>>>()
            .map(join),
        Value::Object(map) => map
            .values()
            .map(refs_of)
            .collect::<Option<Vec<_>>>()
            .map(join),
        _ => Some(Vec::new()),
    }
}

fn join(refs: Vec<Vec<NamespaceRef>>) -> Vec<NamespaceRef> {
    refs.into_iter().flatten().collect()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn parse(src: &str) -> RawWorkflow {
        let id = nika_schema::FileId::new(0);
        nika_schema::parse(src, id, nika_schema::ParseMode::Strict).expect("fixture parses")
    }

    fn gate(known: &KnownValues, wf: &RawWorkflow, n: usize) -> Option<bool> {
        known.gate(&wf.tasks[n].value)
    }

    const FILE: &str = r#"nika: w
inputs:
  pick: { type: string, required: false, default: "claude" }
const:
  seats: ["claude", "codex"]
tasks:
  direct:
    when: ${{ inputs.pick == 'codex' }}
    exec: { command: ["true"] }
  through_with:
    with: { p: "${{ inputs.pick }}" }
    when: ${{ with.p in const.seats }}
    exec: { command: ["true"] }
  on_a_task:
    with: { s: "${{ tasks.direct.status }}" }
    when: ${{ with.s == 'failure' }}
    exec: { command: ["true"] }
"#;

    #[test]
    fn a_run_decides_the_gates_its_inputs_alone_decide_and_a_check_none_of_them() {
        let wf = parse(FILE);
        let bound = BTreeMap::from([("pick".to_owned(), Value::from("codex"))]);
        let run = KnownValues::of_run(&wf, &bound);
        assert_eq!(gate(&run, &wf, 0), Some(true));
        assert_eq!(gate(&run, &wf, 1), Some(true));
        assert_eq!(gate(&run, &wf, 2), None, "a status is nobody's input");
        let default = KnownValues::of_run(&wf, &BTreeMap::new());
        assert_eq!(gate(&default, &wf, 0), Some(false));
        let check = KnownValues::of_file(&wf);
        assert_eq!(gate(&check, &wf, 0), None, "the run may bind another value");
    }

    #[test]
    fn a_call_passes_on_what_is_known_and_nothing_more() {
        let wf = parse(FILE);
        let run = KnownValues::of_run(&wf, &BTreeMap::new());
        let pick = |arg: Value| {
            let args = serde_json::json!({ "pick": arg });
            gate(&run.of_call(&wf, Some(&args)), &wf, 0)
        };
        assert_eq!(pick("codex".into()), Some(true), "a literal");
        assert_eq!(
            pick("${{ inputs.pick }}".into()),
            Some(false),
            "the caller's input"
        );
        assert_eq!(pick("${{ tasks.direct.output }}".into()), None);
        assert_eq!(pick("${{ item }}".into()), None);
        assert_eq!(
            gate(&run.of_call(&wf, None), &wf, 0),
            Some(false),
            "the default"
        );
    }

    /// An input past the cap is unknown from the start, and a call that would build one (a long
    /// literal, an input repeated, a constant repeated) passes on nothing for it: the gate that
    /// reads it stays undecided, which keeps the child on the main path.
    #[test]
    fn a_value_past_the_cap_is_never_kept_nor_built() {
        let wf = parse(FILE);
        let one = |value: Value| BTreeMap::from([("pick".to_owned(), value)]);
        let big = KnownValues::of_run(&wf, &one("x".repeat(MAX_KNOWN_BYTES).into()));
        assert_eq!(
            gate(&big, &wf, 0),
            None,
            "the input itself is too big to keep"
        );
        let run = KnownValues::of_run(&wf, &one("codex".into()));
        assert_eq!(gate(&run, &wf, 0), Some(true));
        for arg in [
            Value::from("${{ inputs.pick }}".repeat(MAX_KNOWN_BYTES / 4)),
            Value::from("y".repeat(MAX_KNOWN_BYTES + 1)),
            serde_json::json!(vec!["${{ const.seats }}"; 64]),
        ] {
            let args = serde_json::json!({ "pick": arg });
            assert_eq!(gate(&run.of_call(&wf, Some(&args)), &wf, 0), None);
        }
        assert_eq!(
            run.key(),
            run.clone().key(),
            "the same values, the same key"
        );
        assert_eq!(
            big.key().len(),
            64,
            "a key's size does not follow its values'"
        );
        assert_ne!(run.key(), KnownValues::of_file(&wf).key());
    }
}
