//! Expansion for consumers that interpret RMUX inline styles.

use rmux_core::formats::{expand_time_tokens, render_status_template, FormatVariables};
use std::borrow::Cow;

/// Keep OSC 7501 text literal through modifiers and layout until `draw_text`.
/// Use the raw runtime expansion for commands, CLI output and terminal titles.
pub(crate) fn render_runtime_draw_template<V: FormatVariables + ?Sized>(
    template: &str,
    variables: &V,
    expand_time: bool,
) -> String {
    let template = if expand_time {
        Cow::Owned(expand_time_tokens(template))
    } else {
        Cow::Borrowed(template)
    };
    render_status_template(&template, variables)
}

/// The draw pass skips controls. Isolate each reported hash on both sides so
/// it neither opens a style nor combines with a neighbouring configured hash.
pub(crate) fn draw_text(expanded: &str) -> Cow<'_, str> {
    if expanded.contains('\0') {
        expanded.replace('\0', "\0#\0").into()
    } else {
        expanded.into()
    }
}

/// Recover plain text for search, control notifications and message history.
pub(crate) fn plain_draw_text(value: &str) -> String {
    value.replace('\0', "#")
}

/// Preserve the draw expansion's hash guards across overlay sanitization.
pub(crate) fn sanitize_draw_text(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch != '\0' && ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

impl super::RuntimeFormatContext<'_> {
    pub(crate) fn with_draw_message(mut self, message: String) -> Self {
        self = self.with_named_value("message", message);
        self.draw_message = true;
        self
    }
}
