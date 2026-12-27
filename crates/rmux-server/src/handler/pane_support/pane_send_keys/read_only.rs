//! Refuse input for a read-only named client or requesting control queue;
//! `send-keys -X` (copy-mode commands) stays available to it.
//!
//! A requester with no client of its own (a plain CLI, or a request off a
//! control queue) is not judged by another client's read-only flag. tmux
//! 3.7b used the default target client's flag: this deliberately diverges. tmux
//! master made the same change in 90ac7184 ("Stop send-keys rejecting pane
//! input when the default target client is readonly by checking the client
//! that ran the command", GitHub issue 5940).

use rmux_proto::{ErrorResponse, Response, RmuxError};

use super::super::super::client_support::LiveClient;
use super::super::super::control_support::{current_control_queue_identity, ManagedClient};
use super::super::super::RequestHandler;

/// The client one `send-keys` runs for, once its read-only flag allowed it.
pub(super) struct SendKeysTargetClient {
    /// The attached terminal client named by `-c` or bound by the queue.
    pub(super) attach_pid: Option<u32>,
}

impl RequestHandler {
    /// Resolves `-c` like tmux `cmd_find_client()` (quietly: `Ok(None)` is a
    /// name that finds no client, and the keys go nowhere), then refuses a
    /// read-only target client. The client never chooses the default target
    /// pane; the copy-mode, key-table and mouse routes still need a terminal
    /// client.
    pub(super) async fn judge_send_keys_target_client(
        &self,
        requester_pid: u32,
        request: &rmux_proto::SendKeysExtRequest,
        target_client: Option<&str>,
    ) -> Result<Option<SendKeysTargetClient>, RmuxError> {
        let resolved = self
            .find_send_keys_target_client(requester_pid, target_client)
            .await?;
        if resolved.is_none() && target_client.is_some() {
            return Ok(None);
        }
        self.refuse_send_keys_from_read_only_client(
            requester_pid,
            request.copy_mode_command,
            resolved.as_ref(),
        )
        .await?;
        let attach_pid = match resolved.map(|client| client.client) {
            Some(ManagedClient::Attach { pid, .. }) => Some(pid),
            Some(ManagedClient::Control(_))
                if request.copy_mode_command
                    || request.dispatch_key_table
                    || request.forward_mouse_event =>
            {
                return Err(RmuxError::Server(
                    "send-keys requires an attached client".to_owned(),
                ));
            }
            Some(ManagedClient::Control(_)) | None => None,
        };
        Ok(Some(SendKeysTargetClient { attach_pid }))
    }

    /// The plain `send-keys -t <pane> <keys>` route, which carries no `-X` and
    /// no `-c`, under the same read-only check as the extended routes.
    pub(in crate::handler) async fn handle_send_keys_for_requester(
        &self,
        requester_pid: u32,
        request: rmux_proto::SendKeysRequest,
    ) -> Response {
        if let Err(error) = self
            .refuse_send_keys_from_read_only_client(requester_pid, false, None)
            .await
        {
            return Response::Error(ErrorResponse { error });
        }
        self.handle_send_keys(request).await
    }

    /// With `-c`, judge the named client,
    /// attached terminal or control client alike (`cmd_find_client()`).
    /// Without it, it is `cmd_find_current_client()`: the requesting client
    /// when it is attached, so a control client attached with `-r` or `-f
    /// read-only` may not send keys from its own queue; for a requester without
    /// a client of its own (a plain CLI, or a request off a control queue),
    /// nothing is refused: a read-only viewer attached to the session must not
    /// block automation that types into a pane (tmux master 90ac7184).
    async fn refuse_send_keys_from_read_only_client(
        &self,
        requester_pid: u32,
        copy_mode_command: bool,
        target_client: Option<&LiveClient>,
    ) -> Result<(), RmuxError> {
        if copy_mode_command {
            return Ok(());
        }
        let read_only = if let Some(client) = target_client {
            client.read_only
        } else if current_control_queue_identity(requester_pid).is_some() {
            self.control_queue_is_read_only(requester_pid).await
        } else {
            false
        };
        if read_only {
            return Err(RmuxError::Server("client is read-only".to_owned()));
        }
        Ok(())
    }
}
