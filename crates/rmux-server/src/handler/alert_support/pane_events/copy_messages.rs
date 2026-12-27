//! One brief notice for every admitted application copy, including inactive panes.

use super::{RequestHandler, StablePaneAlertIdentity};
use crate::handler::attach_support::TransientMessageInputPolicy;

impl RequestHandler {
    pub(super) async fn report_application_copy(
        &self,
        identity: &StablePaneAlertIdentity,
        content: &[u8],
    ) {
        let message = format!(
            "presse-papiers : {} caractères, pane {}",
            String::from_utf8_lossy(content).chars().count(),
            identity.pane_id.as_u32(),
        );
        let sessions = {
            let mut state = self.state.lock().await;
            let Some(target) = identity.resolve(&state) else {
                return;
            };
            let sessions = state
                .window_linked_session_family_list(target.session_name(), target.window_index())
                .into_iter()
                .filter_map(|name| {
                    let session = state.sessions.session(&name)?;
                    Some((
                        name.clone(),
                        session.id(),
                        super::super::display_time(&state.options, &name),
                    ))
                })
                .collect::<Vec<_>>();
            state.add_message(message.clone());
            sessions
        };
        for (name, id, duration) in sessions {
            self.send_attached_overlay_to_session_identity(
                &name,
                id,
                message.clone(),
                Some(duration),
                TransientMessageInputPolicy::DismissAndForward,
            )
            .await;
        }
    }
}
