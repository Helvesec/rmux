//! OSC 7501 program status: capability query and report forwarding.

use super::{InputEndType, InputParser, InputState, ScreenWriter};

impl InputParser {
    pub(crate) fn mark_incomplete_program_status_ambiguous(&mut self) {
        self.ambiguous_program_status =
            matches!(self.state, InputState::EscEnter | InputState::OscString);
    }

    pub(super) fn dispatch_program_status<W: ScreenWriter + ?Sized>(
        &mut self,
        input_len: usize,
        data: &str,
        end: InputEndType,
        writer: &mut W,
    ) {
        let terminator = match end {
            InputEndType::St => "\x1b\\",
            InputEndType::Bel => "\x07",
        };
        // Include the actual numeric prefix (possibly zero-padded) in the cap.
        if input_len + 2 + terminator.len() > 4096 {
            return;
        }
        match self.ch {
            0x07 => self.apply_program_status(
                data,
                InputEndType::Bel,
                self.ambiguous_program_status,
                writer,
            ),
            // Leaving OscString on ESC only begins ST. CAN/SUB and malformed
            // terminators must never mutate records or generate a query reply.
            // ESC also starts a new sequence. Save the old handoff
            // decision until the next byte distinguishes ST from a new OSC.
            0x1b => {
                self.pending_program_status =
                    Some((data.to_owned(), self.ambiguous_program_status));
            }
            _ => {}
        }
    }

    pub(super) fn finish_pending_program_status<W: ScreenWriter + ?Sized>(
        &mut self,
        writer: &mut W,
    ) {
        if let Some((data, ambiguous)) = self.pending_program_status.take() {
            if self.ch == b'\\' {
                // The boundary may also fall between ESC and backslash.
                let ambiguous = ambiguous || self.ambiguous_program_status;
                self.apply_program_status(&data, InputEndType::St, ambiguous, writer);
            }
        }
    }

    fn apply_program_status<W: ScreenWriter + ?Sized>(
        &mut self,
        data: &str,
        end: InputEndType,
        ambiguous: bool,
        writer: &mut W,
    ) {
        let terminator = match end {
            InputEndType::St => "\x1b\\",
            InputEndType::Bel => "\x07",
        };
        if data == "?" {
            self.reply(&format!("\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth{terminator}"));
        } else if ambiguous {
            writer.osc_ambiguous_program_status(data, end);
        } else {
            writer.osc_program_status(data, end);
        }
    }
}
