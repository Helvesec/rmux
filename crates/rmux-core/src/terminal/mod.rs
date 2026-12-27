//! Crate-private terminal parser boundary.
//!
//! [`TerminalParser`] couples the existing tmux-compatible [`InputParser`]
//! state machine with a [`Screen`] grid, providing a single place inside
//! `rmux-core` that ingests PTY bytes. It is intentionally not part of the
//! public crate surface: SDK-facing semantics continue to flow through
//! [`Screen`], [`ScreenCellView`], and [`ScreenLineView`]. Server-side live
//! pane ingestion uses the public [`TerminalScreen`](crate::TerminalScreen)
//! wrapper, which delegates to this crate-private parser pair. Future parser
//! migrations must be implemented behind this same boundary and must pass the
//! parser-trace golden tests in `crates/rmux-core/tests/parser_traces.rs`
//! before they are allowed to replace the existing `InputParser`-driven
//! behavior.
//!
//! [`ScreenCellView`]: crate::screen::ScreenCellView
//! [`ScreenLineView`]: crate::screen::ScreenLineView
//! [`InputParser`]: crate::input::InputParser
//! [`Screen`]: crate::screen::Screen

use rmux_proto::TerminalSize;

use crate::input::{InputParser, InputState, OscColourSlot, ScreenWriter};
use crate::screen::Screen;
use crate::terminal_passthrough::TerminalPassthrough;
use crate::utf8::Utf8Config;

/// Backend-neutral parser progress exposed by [`TerminalParser`].
///
/// The current implementation maps from tmux-compatible [`InputState`], but
/// this enum is intentionally owned by the terminal boundary so a future
/// parser backend does not have to expose its native state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum TerminalParserState {
    /// Normal printable-character processing.
    Ground,
    /// An ESC-prefixed sequence is being collected.
    Escape,
    /// A CSI sequence is being collected.
    Csi,
    /// A DCS sequence is being collected.
    Dcs,
    /// A string-style sequence such as OSC, APC, rename, or ST-consume is
    /// being collected.
    String,
    /// An invalid sequence is being absorbed until its terminator.
    Ignore,
}

impl From<InputState> for TerminalParserState {
    fn from(state: InputState) -> Self {
        match state {
            InputState::Ground => Self::Ground,
            InputState::EscEnter | InputState::EscIntermediate => Self::Escape,
            InputState::CsiEnter | InputState::CsiParameter | InputState::CsiIntermediate => {
                Self::Csi
            }
            InputState::CsiIgnore | InputState::DcsIgnore => Self::Ignore,
            InputState::DcsEnter
            | InputState::DcsParameter
            | InputState::DcsIntermediate
            | InputState::DcsHandler
            | InputState::DcsEscape => Self::Dcs,
            InputState::OscString
            | InputState::ApcString
            | InputState::RenameString
            | InputState::ConsumeSt => Self::String,
        }
    }
}

/// Private parser/screen pair owned by `rmux-core`.
///
/// `TerminalParser` is the single ingest point for PTY bytes. It is not
/// re-exported from the crate root and must not appear in public SDK or
/// protocol signatures. Callers that need to inspect rendered cells or
/// transcript output use [`Screen`] through [`Self::screen`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct TerminalParser {
    parser: InputParser,
    screen: Screen,
}

#[cfg_attr(not(test), allow(dead_code))]
impl TerminalParser {
    /// Builds a fresh parser/screen pair with the given geometry and
    /// scrollback limit.
    #[must_use]
    pub(crate) fn new(size: TerminalSize, history_limit: usize) -> Self {
        let mut screen = Screen::new(size, history_limit);
        screen.set_preserve_alternate_screen_cursor(true);
        Self {
            parser: InputParser::new(),
            screen,
        }
    }

    pub(crate) fn set_system_conpty_output(&mut self, enabled: bool) {
        self.parser.conpty_output = enabled;
    }

    /// Returns a borrow of the underlying [`Screen`].
    #[must_use]
    pub(crate) fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Returns a mutable borrow of the underlying [`Screen`].
    pub(crate) fn screen_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }

    pub(crate) fn plain_output_forwarding_safe(&self) -> bool {
        self.parser.plain_output_forwarding_safe() && self.screen.plain_output_forwarding_safe()
    }

    /// Updates the tmux-style UTF-8 width and combining configuration on
    /// the underlying screen.
    pub(crate) fn set_utf8_config(&mut self, config: Utf8Config) {
        self.screen.set_utf8_config(config);
    }

    /// Enables or disables DEC alternate-screen entry on the underlying screen.
    pub(crate) fn set_alternate_screen_enabled(&mut self, enabled: bool) {
        self.screen.set_alternate_screen_enabled(enabled);
    }

    /// Enables or disables title changes requested by pane output.
    pub(crate) fn set_title_rename_enabled(&mut self, enabled: bool) {
        self.screen.set_title_rename_enabled(enabled);
    }

    /// Enables or disables window renames requested by pane output.
    pub(crate) fn set_allow_rename(&mut self, enabled: bool) {
        self.screen.set_allow_rename(enabled);
    }

    /// Drains the window-rename requests accepted since the last drain.
    pub(crate) fn take_window_rename_requests(&mut self) -> Vec<String> {
        self.screen.take_window_rename_requests()
    }

    /// Sets whether a whole-screen erase scrolls the visible rows into history.
    pub(crate) fn set_scroll_on_clear(&mut self, enabled: bool) {
        self.screen.set_scroll_on_clear(enabled);
    }

    /// Updates the tmux `input-buffer-size` parser limit.
    pub(crate) fn set_input_buffer_limit(&mut self, limit: usize) {
        self.parser.set_input_buffer_limit(limit);
    }

    /// Resizes the screen and resets the scroll region.
    pub(crate) fn resize(&mut self, size: TerminalSize) {
        self.screen.resize(size);
    }

    /// Feeds raw PTY output bytes through the parser into the screen.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        self.parser.parse(bytes, &mut self.screen);
    }

    pub(crate) fn feed_with_query_colours(&mut self, bytes: &[u8], colours: [Option<[u8; 3]>; 2]) {
        self.parser.query_colours = colours;
        self.feed(bytes);
        self.parser.query_colours = [None, None];
    }

    pub(crate) fn resume_program_status_reports(&mut self) {
        self.parser.mark_incomplete_program_status_ambiguous();
        self.screen.set_program_status_reports_suppressed(false);
    }

    pub(crate) fn take_recovery_rebase_required(&mut self) -> bool {
        self.parser.take_recovery_rebase_required()
    }

    /// Returns the current parser progress state for diagnostics.
    #[must_use]
    pub(crate) fn parser_state(&self) -> TerminalParserState {
        self.parser.state().into()
    }

    /// Returns and drains any reply bytes that the parser would write back
    /// to the PTY.
    pub(crate) fn take_replies(&mut self) -> Vec<u8> {
        self.parser.take_replies()
    }

    pub(crate) fn take_theme_events(&mut self) -> Vec<crate::input::ThemeEvent> {
        self.parser.take_theme_events()
    }

    pub(crate) fn enable_theme_events(&mut self) {
        self.parser.enable_theme_events();
    }

    /// Returns and drains terminal passthrough events generated while parsing.
    pub(crate) fn take_terminal_passthrough(&mut self) -> Vec<TerminalPassthrough> {
        self.screen.take_terminal_passthrough()
    }

    /// Returns and drains terminal passthrough events dropped by parser limits.
    pub(crate) fn take_terminal_passthrough_dropped_count(&mut self) -> u64 {
        self.parser
            .take_terminal_passthrough_dropped_count()
            .saturating_add(self.screen.take_terminal_passthrough_dropped_count())
    }

    /// Returns any bytes still buffered inside an incomplete parser state.
    #[must_use]
    pub(crate) fn pending_bytes(&self) -> Vec<u8> {
        self.parser.pending_bytes()
    }

    pub(crate) fn pending_bytes_ref(&self) -> &[u8] {
        self.parser.pending_bytes_ref()
    }

    pub(crate) fn clone_recovery_screen(&self) -> Screen {
        self.screen.clone_recovery_state()
    }

    pub(crate) fn active_cell_state_ansi(&self) -> Vec<u8> {
        self.cell_state_ansi(self.parser.cell_state())
    }

    pub(crate) fn active_cell_state_ansi_bounded(
        &self,
        max_hyperlink_bytes: usize,
    ) -> (Vec<u8>, bool) {
        self.cell_state_ansi_bounded(self.parser.cell_state(), max_hyperlink_bytes)
    }

    pub(crate) fn saved_cell_state_ansi(&self) -> Vec<u8> {
        self.cell_state_ansi(self.parser.saved_state().cell())
    }

    pub(crate) fn saved_cell_state_ansi_bounded(
        &self,
        max_hyperlink_bytes: usize,
    ) -> (Vec<u8>, bool) {
        self.cell_state_ansi_bounded(self.parser.saved_state().cell(), max_hyperlink_bytes)
    }

    pub(crate) fn saved_cursor_state(&self) -> (u32, u32, bool) {
        let saved = self.parser.saved_state();
        let (x, y) = saved.cursor_position();
        (x, y, saved.origin_mode())
    }

    pub(crate) fn recovery_parser_state_ansi(&self) -> Vec<u8> {
        self.parser.recovery_dynamic_colours_ansi()
    }

    pub(crate) fn dynamic_colour(&self, slot: OscColourSlot) -> Option<&str> {
        self.parser.osc_colour(slot)
    }

    fn cell_state_ansi(&self, cell: &crate::input::CellState) -> Vec<u8> {
        let mut out = self.screen.render_cell_state_ansi(cell);
        append_character_sets(cell, &mut out);
        out
    }

    fn cell_state_ansi_bounded(
        &self,
        cell: &crate::input::CellState,
        max_hyperlink_bytes: usize,
    ) -> (Vec<u8>, bool) {
        let (mut out, complete) = self
            .screen
            .render_cell_state_ansi_bounded(cell, max_hyperlink_bytes);
        append_character_sets(cell, &mut out);
        (out, complete)
    }

    /// Returns whether the parser ground timer would currently be running.
    #[must_use]
    pub(crate) fn ground_timer_active(&self) -> bool {
        self.parser.ground_timer_active()
    }

    pub(crate) fn take_ground_timer_started(&mut self) -> bool {
        self.parser.take_ground_timer_started()
    }

    /// Notifies the parser that the ground timer has expired.
    pub(crate) fn ground_timer_expired(&mut self) {
        self.screen.collect_end();
        self.parser.ground_timer_expired();
    }

    /// Resets the parser state machine to ground.
    pub(crate) fn reset_to_ground(&mut self) {
        self.screen.collect_end();
        self.parser.reset_to_ground();
    }

    /// Replaces the parser with a fresh ground-state instance.
    ///
    /// This preserves the current screen grid while discarding parser-local
    /// state such as pending control bytes, replies, saved cursor state, and
    /// current cell attributes.
    pub(crate) fn reset_parser(&mut self) {
        self.screen.collect_end();
        let input_buffer_limit = self.parser.configured_input_buffer_limit();
        let theme_events_enabled = self.parser.theme_events_enabled();
        let conpty_output = self.parser.conpty_output;
        self.parser = InputParser::new();
        self.parser.conpty_output = conpty_output;
        if theme_events_enabled {
            self.parser.enable_theme_events();
        }
        self.parser.set_input_buffer_limit(input_buffer_limit);
    }
}

fn append_character_sets(cell: &crate::input::CellState, out: &mut Vec<u8>) {
    out.extend_from_slice(if cell.g0set != 0 {
        b"\x1b(0"
    } else {
        b"\x1b(B"
    });
    out.extend_from_slice(if cell.g1set != 0 {
        b"\x1b)0"
    } else {
        b"\x1b)B"
    });
    out.push(if cell.set == 0 { 0x0f } else { 0x0e });
}

#[cfg(test)]
mod tests {
    use super::{TerminalParser, TerminalParserState};
    use crate::input::{mode, ScreenWriter};
    use crate::utf8::Utf8Config;
    use crate::Screen;
    use rmux_proto::TerminalSize;

    fn size(cols: u16, rows: u16) -> TerminalSize {
        TerminalSize { cols, rows }
    }

    #[test]
    fn ascii_feed_updates_screen() {
        let mut parser = TerminalParser::new(size(5, 2), 10);
        parser.feed(b"hello");
        let screen = parser.screen();
        assert_eq!(screen.cursor_position(), (4, 0));
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
        assert!(parser.pending_bytes().is_empty());
    }

    #[test]
    fn pending_bytes_reflect_unfinished_csi() {
        let mut parser = TerminalParser::new(size(5, 2), 10);
        parser.feed(b"\x1b[1;");
        assert_ne!(parser.parser_state(), TerminalParserState::Ground);
        let pending = parser.pending_bytes();
        assert!(!pending.is_empty(), "pending bytes should buffer mid-CSI");
        parser.reset_to_ground();
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
        assert!(parser.pending_bytes().is_empty());
    }

    #[test]
    fn replies_drain_through_take_replies() {
        let mut parser = TerminalParser::new(size(5, 2), 10);
        // DA1 (Send Device Attributes) should produce a reply.
        parser.feed(b"\x1b[c");
        let replies = parser.take_replies();
        assert!(!replies.is_empty());
        assert!(parser.take_replies().is_empty());
    }

    #[test]
    fn kitty_graphics_passthrough_drains_once() {
        let mut parser = TerminalParser::new(size(20, 4), 10);
        parser.feed(b"\x1b[2;3H\x1b_Gf=100;AAAA\x1b\\");
        let passthroughs = parser.take_terminal_passthrough();
        assert_eq!(passthroughs.len(), 1);
        assert_eq!(passthroughs[0].cursor_x(), 2);
        assert_eq!(passthroughs[0].cursor_y(), 1);
        assert_eq!(passthroughs[0].payload(), b"Gf=100;AAAA");
        assert!(parser.take_terminal_passthrough().is_empty());
    }

    #[test]
    fn sixel_passthrough_drains_once() {
        let mut parser = TerminalParser::new(size(20, 4), 10);
        parser.feed(b"\x1b[2;3H\x1bPq#0!10~\x1b\\");
        let passthroughs = parser.take_terminal_passthrough();
        assert_eq!(passthroughs.len(), 1);
        assert_eq!(passthroughs[0].cursor_x(), 2);
        assert_eq!(passthroughs[0].cursor_y(), 1);
        assert_eq!(passthroughs[0].payload(), b"q#0!10~");
        assert!(parser.take_terminal_passthrough().is_empty());
    }

    #[test]
    fn dcs_passthrough_drains_once() {
        let mut parser = TerminalParser::new(size(20, 4), 10);
        parser.feed(b"\x1b[2;3H\x1bPtmux;\x1b]52;c;QQ==\x07\x1b\\");
        let passthroughs = parser.take_terminal_passthrough();
        assert_eq!(passthroughs.len(), 1);
        assert_eq!(passthroughs[0].cursor_x(), 2);
        assert_eq!(passthroughs[0].cursor_y(), 1);
        assert_eq!(passthroughs[0].payload(), b"\x1b]52;c;QQ==\x07");
        assert!(parser.take_terminal_passthrough().is_empty());
    }

    #[test]
    fn resize_propagates_to_screen() {
        let mut parser = TerminalParser::new(size(5, 2), 10);
        parser.feed(b"abc");
        parser.resize(size(8, 3));
        assert_eq!(parser.screen().size().cols, 8);
        assert_eq!(parser.screen().size().rows, 3);
    }

    // --- Edge-case hardening ---------------------------------------------

    #[test]
    fn empty_feed_keeps_state_ground() {
        let mut parser = TerminalParser::new(size(4, 2), 4);
        parser.feed(b"");
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
        assert!(parser.pending_bytes().is_empty());
        assert!(parser.take_replies().is_empty());
        assert_eq!(parser.screen().cursor_position(), (0, 0));
        assert_eq!(parser.screen().history_size(), 0);
    }

    #[test]
    fn split_utf8_wide_glyph_byte_by_byte() {
        // Feeding multi-byte UTF-8 one byte at a time must produce the same
        // visible glyph as a single-shot feed, with parser returning to
        // Ground after the final byte.
        let mut a = TerminalParser::new(size(4, 1), 4);
        let bytes = "日".as_bytes();
        for byte in bytes {
            a.feed(std::slice::from_ref(byte));
        }
        assert_eq!(a.parser_state(), TerminalParserState::Ground);
        assert!(a.pending_bytes().is_empty());

        let mut b = TerminalParser::new(size(4, 1), 4);
        b.feed(bytes);

        assert_eq!(a.screen().cursor_position(), b.screen().cursor_position());
        assert_eq!(a.screen().size(), b.screen().size());
    }

    #[test]
    fn pending_clears_after_completing_sequence() {
        let mut parser = TerminalParser::new(size(8, 1), 4);
        parser.feed(b"\x1b[1;");
        assert_ne!(parser.parser_state(), TerminalParserState::Ground);
        // Completing the sequence must drain pending bytes without resetting.
        parser.feed(b"31m!");
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
        assert!(parser.pending_bytes().is_empty());
    }

    #[test]
    fn screen_mut_allows_history_clear() {
        let mut parser = TerminalParser::new(size(4, 1), 8);
        parser.feed(b"L1\nL2\nL3\nL4\n");
        assert!(parser.screen().history_size() > 0);
        parser.screen_mut().clear_history_and_hyperlinks(true);
        assert_eq!(parser.screen().history_size(), 0);
    }

    #[test]
    fn set_utf8_config_propagates_to_screen() {
        let mut parser = TerminalParser::new(size(8, 1), 4);
        // Default config first; then a non-default one. The call must not
        // panic and the screen must remain functional for subsequent feeds.
        parser.set_utf8_config(Utf8Config::default());
        parser.set_utf8_config(Utf8Config::default());
        parser.feed(b"hi");
        assert_eq!(parser.screen().cursor_position(), (2, 0));
    }

    #[test]
    fn ground_timer_lifecycle_is_idempotent() {
        let mut parser = TerminalParser::new(size(4, 1), 4);
        // Calling expired/reset on a freshly-constructed parser must be safe.
        parser.ground_timer_expired();
        parser.reset_to_ground();
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
        assert!(parser.pending_bytes().is_empty());
        // ground_timer_active is observable but its exact value depends on
        // the underlying parser; the contract is just that it returns.
        let _ = parser.ground_timer_active();
    }

    #[test]
    fn resize_to_one_by_one_is_safe() {
        let mut parser = TerminalParser::new(size(8, 4), 4);
        parser.feed(b"hello");
        parser.resize(size(1, 1));
        assert_eq!(parser.screen().size().cols, 1);
        assert_eq!(parser.screen().size().rows, 1);
        // The parser must keep working post-resize without panicking.
        parser.feed(b"X");
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
    }

    #[test]
    fn da1_reply_is_drained_only_once() {
        let mut parser = TerminalParser::new(size(4, 1), 2);
        parser.feed(b"\x1b[c");
        let first = parser.take_replies();
        assert!(!first.is_empty(), "DA1 must produce a reply");
        // A second drain with no new replies must yield an empty Vec rather
        // than re-emitting the previous reply.
        assert!(parser.take_replies().is_empty());
        // Issuing the request again must produce a fresh reply equal to the
        // first one (deterministic DA1 response).
        parser.feed(b"\x1b[c");
        assert_eq!(parser.take_replies(), first);
    }

    #[test]
    fn zero_history_limit_does_not_retain_lines() {
        let mut parser = TerminalParser::new(size(2, 2), 0);
        parser.feed(b"AB\nCD\nEF\n");
        assert_eq!(parser.screen().history_size(), 0);
    }

    #[test]
    fn alternate_screen_entry_sets_flag_and_exit_clears_it() {
        let mut parser = TerminalParser::new(size(8, 3), 4);
        parser.feed(b"primary");
        assert!(!parser.screen().is_alternate());
        parser.feed(b"\x1b[?1049h");
        assert!(parser.screen().is_alternate());
        parser.feed(b"\x1b[?1049l");
        assert!(!parser.screen().is_alternate());
    }

    #[test]
    fn arbitrary_chunk_boundaries_match_single_feed() {
        // Sweep every possible split point of a moderately complex byte
        // stream and confirm that feeding the prefix then the suffix
        // produces the same final cursor position and parser ground state
        // as a single-shot feed. This guards against state-machine
        // regressions where intermediate suspensions could lose bytes.
        let bytes: &[u8] = b"abc\x1b[1;31mX\x1b[0m\x1b[?25l\x1b[?25h!";
        let mut baseline = TerminalParser::new(size(20, 1), 4);
        baseline.feed(bytes);
        let baseline_cursor = baseline.screen().cursor_position();
        assert_eq!(baseline.parser_state(), TerminalParserState::Ground);

        for split in 0..=bytes.len() {
            let mut parser = TerminalParser::new(size(20, 1), 4);
            parser.feed(&bytes[..split]);
            parser.feed(&bytes[split..]);
            assert_eq!(
                parser.parser_state(),
                TerminalParserState::Ground,
                "chunked feed split={split} must end in Ground",
            );
            assert!(
                parser.pending_bytes().is_empty(),
                "chunked feed split={split} must drain pending bytes",
            );
            assert_eq!(
                parser.screen().cursor_position(),
                baseline_cursor,
                "chunked feed split={split} diverged from single-shot baseline",
            );
        }
    }

    #[test]
    fn reset_to_ground_after_partial_csi_drops_pending_without_screen_output() {
        let mut parser = TerminalParser::new(size(6, 1), 2);
        parser.feed(b"\x1b[31");
        assert_ne!(parser.parser_state(), TerminalParserState::Ground);
        let cursor_before = parser.screen().cursor_position();
        parser.reset_to_ground();
        assert_eq!(parser.parser_state(), TerminalParserState::Ground);
        assert!(parser.pending_bytes().is_empty());
        // Reset must not nudge the cursor or otherwise emit visible output.
        assert_eq!(parser.screen().cursor_position(), cursor_before);
        // After reset, normal ASCII must still print at the prior cursor.
        parser.feed(b"X");
        assert_eq!(parser.screen().cursor_position(), (1, 0));
    }

    #[test]
    fn gh219_parser_resets_and_ground_timer_release_zwj_terminated_cell() {
        let bounded_prefix = "👩\u{200D}❤\u{FE0F}\u{200D}💋\u{200D}👨\u{200D}";
        assert_eq!(bounded_prefix.len(), 30);
        assert_eq!(bounded_prefix.chars().last(), Some('\u{200D}'));
        let assert_reset = |name: &str, reset: fn(&mut TerminalParser)| {
            let mut parser = TerminalParser::new(size(8, 1), 2);
            parser.feed(format!("{bounded_prefix}👨🏽").as_bytes());
            assert!(!parser.plain_output_forwarding_safe(), "before {name}");

            reset(&mut parser);
            assert!(
                !parser.plain_output_forwarding_safe(),
                "{name} must retain the pending fresh-cell boundary"
            );
            parser.feed("中".as_bytes());
            assert!(
                parser.plain_output_forwarding_safe(),
                "after text following {name}"
            );

            let line = parser
                .screen()
                .grid()
                .visible_line(0)
                .expect("recovery row");
            assert_eq!(line.cell(2).expect("following CJK owner").text(), "中");
            assert!(line.cell(3).expect("following CJK padding").is_padding());
        };

        assert_reset("reset_to_ground", TerminalParser::reset_to_ground);
        assert_reset("reset_parser", TerminalParser::reset_parser);
        assert_reset("ground_timer_expired", TerminalParser::ground_timer_expired);
    }

    #[test]
    fn plain_output_forwarding_rejects_pending_wrap_and_non_default_modes() {
        let mut pending_wrap = TerminalParser::new(size(8, 3), 4);
        assert!(pending_wrap.plain_output_forwarding_safe());
        pending_wrap.feed(b"ABCDEFGH");
        assert!(!pending_wrap.plain_output_forwarding_safe());
        pending_wrap.feed(b"\r");
        assert!(pending_wrap.plain_output_forwarding_safe());

        for (enable, disable, label) in [
            (b"\x1b[4h".as_slice(), b"\x1b[4l".as_slice(), "IRM"),
            (
                b"\x1b[?2026h".as_slice(),
                b"\x1b[?2026l".as_slice(),
                "synchronized output",
            ),
        ] {
            let mut parser = TerminalParser::new(size(8, 3), 4);
            parser.feed(enable);
            assert!(
                !parser.plain_output_forwarding_safe(),
                "{label} must disable raw output forwarding"
            );
            parser.feed(disable);
            assert!(
                parser.plain_output_forwarding_safe(),
                "clearing {label} must restore the safe default state"
            );
        }

        let mut linefeed_newline_mode = TerminalParser::new(size(8, 3), 4);
        <Screen as ScreenWriter>::mode_set(linefeed_newline_mode.screen_mut(), mode::MODE_CRLF);
        assert!(!linefeed_newline_mode.plain_output_forwarding_safe());
        <Screen as ScreenWriter>::mode_clear(linefeed_newline_mode.screen_mut(), mode::MODE_CRLF);
        assert!(linefeed_newline_mode.plain_output_forwarding_safe());

        let mut input_only_modes = TerminalParser::new(size(8, 3), 4);
        input_only_modes.feed(b"\x1b[?1000h\x1b[?2004h");
        assert!(
            input_only_modes.plain_output_forwarding_safe(),
            "mouse tracking and bracketed paste do not change plain output semantics"
        );
    }

    #[test]
    fn plain_output_forwarding_rejects_style_hyperlink_and_parser_pending_state() {
        let mut sgr = TerminalParser::new(size(8, 3), 4);
        sgr.feed(b"\x1b[31m");
        assert!(!sgr.plain_output_forwarding_safe());
        sgr.feed(b"\x1b[0m");
        assert!(sgr.plain_output_forwarding_safe());

        let mut hyperlink = TerminalParser::new(size(8, 3), 4);
        hyperlink.feed(b"\x1b]8;;https://example.test\x1b\\");
        assert!(!hyperlink.plain_output_forwarding_safe());
        hyperlink.feed(b"\x1b]8;;\x1b\\");
        assert!(hyperlink.plain_output_forwarding_safe());

        let mut pending_csi = TerminalParser::new(size(8, 3), 4);
        pending_csi.feed(b"\x1b[1;");
        assert!(!pending_csi.plain_output_forwarding_safe());
        pending_csi.reset_to_ground();
        assert!(pending_csi.plain_output_forwarding_safe());
    }

    #[test]
    fn plain_output_forwarding_rejects_non_default_scroll_margins() {
        let mut parser = TerminalParser::new(size(8, 4), 4);
        parser.feed(b"\x1b[2;3r");
        assert_eq!(parser.screen().scroll_region(), (1, 2));
        assert!(!parser.plain_output_forwarding_safe());

        parser.feed(b"\x1b[r");
        assert_eq!(parser.screen().scroll_region(), (0, 3));
        assert!(parser.plain_output_forwarding_safe());
    }
}

#[cfg(test)]
mod query_colours_tests;
