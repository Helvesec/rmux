//! OSC 133 has no effect until its BEL or complete ST terminator arrives.

use super::{InputParser, ScreenWriter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellMark {
    Prompt,
    Output,
    Finished,
}

impl ShellMark {
    pub(crate) fn parse(data: &str) -> Option<Self> {
        let mut fields = data.split(';');
        match fields.next()? {
            "A" => Some(Self::Prompt),
            "C" => Some(Self::Output),
            // D may omit the exit status. Do not close an epoch on a
            // malformed status, even when the command token is exact.
            "D" => {
                if let Some(code) = fields.next() {
                    if !code.bytes().all(|c| c.is_ascii_digit()) || code.parse::<u8>().is_err() {
                        return None;
                    }
                }
                Some(Self::Finished)
            }
            _ => None,
        }
    }
}

impl InputParser {
    pub(super) fn dispatch_shell_integration<W: ScreenWriter + ?Sized>(
        &mut self,
        data: &str,
        writer: &mut W,
    ) {
        match self.ch {
            0x07 => writer.osc_shell_integration(data),
            // Like OSC 7501, defer the effect until the next byte confirms ST.
            0x1b => self.pending_shell_integration = Some(data.to_owned()),
            _ => {} // CAN/SUB cancel the mark, as do malformed terminators.
        }
    }

    pub(super) fn finish_pending_shell_integration<W: ScreenWriter + ?Sized>(
        &mut self,
        writer: &mut W,
    ) {
        if let Some(data) = self.pending_shell_integration.take() {
            if self.ch == b'\\' {
                writer.osc_shell_integration(&data);
            }
        }
    }
}
