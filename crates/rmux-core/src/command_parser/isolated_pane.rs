use std::path::PathBuf;
use std::str::FromStr;

use rmux_proto::{PaneId, PaneRespawnRequest, PaneTargetRef, ProcessCommand, Request, SessionName};

/// Exact daemon identity for an isolated launch. A slot can change between
/// parsing the command and installing the next terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedPane(PaneTargetRef);

impl FromStr for IsolatedPane {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        const INVALID: &str = "expected SESSION:%ID from #{session_name}:#{pane_id}";
        let (name, id) = value.split_once(":%").ok_or(INVALID)?;
        let session = SessionName::from_canonical(name).map_err(|_| INVALID)?;
        if session.as_str() != name || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(INVALID);
        }
        let id = id.parse::<u32>().map_err(|_| INVALID)?;
        Ok(Self(PaneTargetRef::by_id(session, PaneId::new(id))))
    }
}

impl IsolatedPane {
    /// Resolve by ID, refuse live processes and retain the new terminal in
    /// one server operation. Even a single word is an executable, never shell text.
    #[must_use]
    pub fn respawn(
        self,
        start_directory: Option<PathBuf>,
        environment: Vec<String>,
        argv: Vec<String>,
    ) -> Request {
        Request::PaneRespawn(Box::new(PaneRespawnRequest {
            target: self.0,
            kill: false,
            start_directory,
            environment: (!environment.is_empty()).then_some(environment),
            command: None,
            process_command: Some(ProcessCommand::Argv(argv)),
            keep_alive_on_exit: Some(true),
        }))
    }
}
