// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The model a session is seated on, selected the way its adapter offers it: through the
//! session's model option, its answer read back, or through the legacy model list.

use nika_kernel::ai::harness::{HarnessError, HarnessRequest, ModelProvenance};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::{Driver, ID_SESSION_SEAT, seats};
use crate::wire;

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// Select `wanted` through the session's model option `config_id` (its offered `value`),
    /// then read the answer back: the configuration the session reports after it, or the
    /// selection's refusal when the peer did not confirm the model.
    pub(super) async fn select_option(
        &mut self,
        sid: &str,
        wanted: &str,
        (config_id, value): (String, Value),
    ) -> Result<Option<Value>, HarnessError> {
        self.selection.model_option = Some(config_id.clone());
        self.selection.transmitted_model = value.as_str().map(str::to_owned);
        self.send_request(
            ID_SESSION_SEAT,
            wire::METHOD_SET_CONFIG_OPTION,
            &wire::SetConfigOptionParams {
                session_id: sid.to_owned(),
                config_id,
                value: value.clone(),
            },
        )
        .await?;
        let answered: Value = self
            .await_response(ID_SESSION_SEAT, "session/set_config_option")
            .await?;
        // ACP returns an object containing the complete configuration, not the
        // array itself. Never recycle session/new's stale currentValue or promote
        // the requested value into an observation when the peer did not confirm it.
        let confirmed =
            seats::current_model(seats::model_option(answered.get("configOptions")), None);
        self.observe(confirmed, ModelProvenance::ConfirmedSelection);
        if self.observed_model.as_deref() != value.as_str() || self.observed_model.is_none() {
            return Err(HarnessError::Selection {
                reason: format!(
                    "the harness did not confirm requested model `{wanted}` after \
                     selection (it reports {}; name that exact id to accept it, no \
                     prompt was sent)",
                    self.observed_model
                        .as_deref()
                        .map_or_else(|| "none".to_owned(), |m| format!("`{m}`"))
                ),
                selection: None,
            });
        }
        Ok(answered.get("configOptions").cloned())
    }

    /// Select `model_id` (asked as `wanted`) through the legacy model list, which answers no
    /// configuration: a requested effort cannot be judged then, and refuses before any prompt.
    pub(super) async fn select_legacy(
        &mut self,
        sid: &str,
        wanted: &str,
        model_id: String,
        request: &HarnessRequest,
    ) -> Result<(), HarnessError> {
        // A legacy selection answers no configuration: its efforts cannot be re-read.
        if let Some(effort) = &request.requested_effort {
            return Err(HarnessError::Selection {
                reason: format!(
                    "the harness selects `{wanted}` only through the legacy model list, \
                     which reports no refreshed options — reasoning effort `{effort}` \
                     cannot be judged for it (no prompt was sent)"
                ),
                selection: None,
            });
        }
        self.selection.model_option = Some(wire::METHOD_SET_MODEL.to_owned());
        self.selection.transmitted_model = Some(model_id.clone());
        self.send_request(
            ID_SESSION_SEAT,
            wire::METHOD_SET_MODEL,
            &wire::SetModelParams {
                session_id: sid.to_owned(),
                model_id: model_id.clone(),
            },
        )
        .await?;
        let _: Value = self
            .await_response(ID_SESSION_SEAT, "session/set_model")
            .await?;
        self.observe(Some(model_id), ModelProvenance::AcceptedRequest);
        Ok(())
    }
}
