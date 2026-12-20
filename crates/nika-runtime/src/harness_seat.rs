// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Composer seat line. This crate is at the 15k wall.

#[cfg(feature = "access-harness")]
pub(crate) type Seat = Option<nika_verb_agent::harness_path::HarnessSeat>;
#[cfg(not(feature = "access-harness"))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seat;

#[cfg(feature = "access-harness")]
pub(crate) fn seat_from_env() -> Result<Seat, nika_kernel::HttpError> {
    let Some(b) = nika_harness::seat_from_env().map_err(nika_harness::seat_http_err)? else {
        return Ok(None);
    };
    let id = declared_id();
    let turns = id.as_deref().is_some_and(nika_harness::applies_max_turns);
    nika_verb_agent::harness_path::HarnessSeat::from_backend(std::sync::Arc::new(b))
        .map(|seat| Some(drawing(seat.applying_max_turns(turns), id.as_deref())))
        .map_err(nika_harness::seat_http_err)
}

/// The seat with the engine's image tool server (`images.draw:`) when the route registry
/// serves the seat `id` the engine's tools (`claude-code`), the image channel its application
/// brings of its own as the registry names it, and the witness each reference read of a draw
/// runs under ([`witnessed_read`]). Any other seat is given no server, so it refuses a draw
/// before the first prompt.
#[cfg(feature = "access-harness")]
fn drawing(
    seat: nika_verb_agent::harness_path::HarnessSeat,
    id: Option<&str>,
) -> nika_verb_agent::harness_path::HarnessSeat {
    let row = id.and_then(nika_types::access::HarnessRuntime::lookup);
    let channel = row.and_then(|row| row.image_channel);
    let seat = if row.is_some_and(|row| row.serves_engine_tools) {
        seat.serving_draw(
            std::sync::Arc::new(nika_harness::DrawServer::new()),
            channel,
        )
    } else {
        seat.with_image_channel(channel)
    };
    seat.witnessing_reads(std::sync::Arc::new(witnessed_read))
}

/// One builtin call of a served draw with `witness` as its fs boundary's collector, the
/// attempt's own shadowed for that call alone: the draw journals the read's decision when it
/// judges the reference, and the task's settle does not journal it again.
#[cfg(feature = "access-harness")]
fn witnessed_read(
    witness: std::sync::Arc<nika_cap::PermitWitness>,
    call: nika_verb_agent::harness_path::BuiltinCall<'_>,
) -> nika_verb_agent::harness_path::BuiltinCall<'_> {
    Box::pin(nika_builtin::witness::scope_attempt_witness(witness, call))
}

#[expect(clippy::unnecessary_wraps, reason = "the ON arm fails · shared shape")]
#[cfg(not(feature = "access-harness"))]
pub(crate) const fn seat_from_env() -> Result<Seat, nika_kernel::HttpError> {
    Ok(Seat)
}

#[cfg(feature = "access-harness")]
pub(crate) fn declared_id() -> Option<String> {
    nika_harness::declared_adapter_id()
}

#[cfg(not(feature = "access-harness"))]
pub(crate) const fn declared_id() -> Option<String> {
    None
}

impl<S, T, H, P, D, C> crate::Runtime<S, T, H, P, D, C> {
    /// Attach one selected backend under the seat `id`, which the tasks the plan routes there
    /// ride and no other does; a plan whose tasks ride two seats attaches two. The `id` also
    /// decides whether a task's `max_turns:` is sent to the seat or refused before anything is
    /// sent (`nika_harness::applies_max_turns`).
    ///
    /// # Errors
    /// Refuses when the adapter cannot be seated or the admitted project
    /// cannot be held as the received-image room.
    #[cfg(feature = "access-harness")]
    pub fn with_harness_backend(
        self,
        backend: std::sync::Arc<dyn nika_kernel::ai::harness::DynAgentBackend>,
        id: String,
    ) -> Result<Self, nika_kernel::HttpError> {
        let seat = nika_verb_agent::harness_path::HarnessSeat::from_backend(backend)
            .map_err(nika_harness::seat_http_err)?
            .applying_max_turns(nika_harness::applies_max_turns(&id));
        let seat = drawing(seat, Some(&id));
        let mut runtime = self.seated(Some(id.clone()), Some(seat))?;
        runtime.harness_seat_id = Some(id);
        Ok(runtime)
    }

    /// Seat a harness with the admitted project held as its image room and as
    /// its session root (NIK-266): the agent works in the project the run was
    /// admitted for, never in whatever directory the host process happens to
    /// sit in (a service's own cwd is unrelated to the workflow). A refused
    /// anchor refuses the seat: there is no ambient store. Without a project
    /// root the seat keeps the launch directory, which IS the project root of
    /// a local run, no store is attached and a received image fails its task.
    #[cfg(feature = "access-harness")]
    pub(crate) fn with_seat(self, seat: Seat) -> Result<Self, nika_kernel::HttpError> {
        let id = self.harness_seat_id.clone();
        self.seated(id, seat)
    }

    /// [`Self::with_seat`] under the name a task is routed to it by, when it has one.
    #[cfg(feature = "access-harness")]
    fn seated(mut self, id: Option<String>, seat: Seat) -> Result<Self, nika_kernel::HttpError> {
        let Some(mut seat) = seat else {
            return Ok(self);
        };
        if let Some(root) = &self.config.sandbox_root {
            seat.cwd.clone_from(root);
        }
        // Named for a plan's routing; unnamed for a run with no plan, whose one seat it is.
        if let Some(id) = id {
            self.agent = self.agent.with_named_harness_seat(id, seat.clone());
        }
        self.agent = self.agent.with_harness_seat(seat);
        // One room per run, whichever seat an image comes from.
        if self.image_room.is_some() {
            return Ok(self);
        }
        let Some(project_path) = &self.config.sandbox_root else {
            return Ok(self);
        };
        let room = nika_runtime_laws::image_room::ImageRoom::open(project_path).map_err(|e| {
            nika_harness::seat_http_err(format!("image room {}: {e}", project_path.display()))
        })?;
        let room = std::sync::Arc::new(room);
        self.image_room = Some(std::sync::Arc::clone(&room));
        self.agent = self.agent.with_harness_image_store(room);
        Ok(self)
    }

    #[expect(clippy::unnecessary_wraps, reason = "the ON arm fails · shared shape")]
    #[cfg(not(feature = "access-harness"))]
    pub(crate) fn with_seat(self, seat: Seat) -> Result<Self, nika_kernel::HttpError> {
        let Seat = seat;
        Ok(self)
    }
}
