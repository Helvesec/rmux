//! OSC 7501 describes a pane. Even matching foreground probes cannot
//! authenticate the writer of queued bytes or an inherited app name.
use super::RuntimeFormatContext;
use rmux_core::{PaneId, ProgramStatus};
use rmux_proto::ProgramStatusState;
use serde_json::{json, Value};

fn pane_summary(pane: PaneId, status: &ProgramStatus) -> Value {
    json!({
        "pane_id": format!("%{}", pane.as_u32()),
        "scope": "pane",
        "author_verified": false,
        "observed": status.observed(),
        "summary": status.summary(),
    })
}

// This label is safe to render without interpreting any reported text.
fn pane_label(pane: PaneId, state: ProgramStatusState) -> String {
    let report = match state {
        ProgramStatusState::Blocked => "an input request",
        _ => state.as_str(),
    };
    format!("Pane %{} reported {report} (author unknown)", pane.as_u32())
}

impl RuntimeFormatContext<'_> {
    pub(super) fn session_program_status_json(&self) -> Option<String> {
        let state = self.state?;
        let session = self.session?;
        let mut panes = Vec::new();
        for (window_index, window) in session.windows() {
            for pane in window.panes() {
                let Some(status) = state.pane_program_status(session.name(), pane.id()) else {
                    continue;
                };
                let mut entry = pane_summary(pane.id(), &status);
                entry["window_index"] = json!(window_index);
                entry["pane_index"] = json!(crate::pane_indices::visible_pane_index(
                    session,
                    &state.options,
                    window_index,
                    pane.index()
                ));
                panes.push(entry);
            }
        }
        Some(json!({"version": 1, "panes": panes}).to_string())
    }

    pub(super) fn pane_program_status(&self, field: &str) -> Option<String> {
        let pane_id = self.pane?.id();
        let status = self
            .state?
            .pane_program_status(self.session?.name(), pane_id)?;
        if field == "json" {
            let mut pane = pane_summary(pane_id, &status);
            pane["version"] = json!(1);
            pane["records"] = json!(status.records());
            return Some(pane.to_string());
        }
        let record = status.summary()?;
        match field {
            "label" => Some(pane_label(pane_id, record.state)),
            "state" => Some(record.state.as_str().to_owned()),
            "app" => record.app,
            "id" => Some(record.id),
            "kind" => record.kind,
            "progress" => record.progress.map(|value| value.to_string()),
            "title" => record.title,
            "message" => record.message,
            _ => None,
        }
    }
}
