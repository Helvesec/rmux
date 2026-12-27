#[cfg(test)]
pub(crate) mod initial_render_observer;
use rmux_core::input::{
    mode, Colour, GridAttr, COLOUR_DEFAULT, COLOUR_FLAG_256, COLOUR_FLAG_RGB, COLOUR_NONE,
    COLOUR_TERMINAL,
};
use rmux_core::style::{parse_colour, Style};
use rmux_core::{text_width as tmux_text_width, OptionStore, Pane, PaneGeometry, Screen};

use crate::client_format::ClientLoopSnapshot;
use crate::copy_mode::CopyModeRenderSnapshot;
use crate::format_runtime::{render_runtime_template, RuntimeFormatContext};
use crate::pane_terminals::HandlerState;
mod borders;
mod client_title;
mod clock_mode;
mod copy_mode_line_numbers;
mod copy_mode_position;
#[cfg(test)]
#[path = "renderer/copy_mode_tests.rs"]
mod copy_mode_tests;
mod display_panes;
mod fill;
#[cfg(test)]
#[path = "renderer/fill_tests.rs"]
mod fill_tests;
mod format_draw;
mod overlay;
mod pane_delta;
mod pane_row;
mod pane_screen;
mod pane_scrollbar;
mod popup_cursor;
mod projection;
mod status;
#[cfg(feature = "web")]
mod web_scene;
#[cfg(test)]
use borders::{border_cells, BorderCell, BorderStyle};
use borders::{
    render_cells, render_pane_border_status_lines as render_border_status, runtime_border_cells,
};
pub(crate) use client_title::{expand_client_title, ClientTitleContext};
#[cfg_attr(windows, allow(unused_imports))]
pub(crate) use clock_mode::{
    render_clock_overlay, render_clock_restore_frame, ClockPaneRenderData, ClockPaneRestoreData,
};
pub(crate) use copy_mode_position::render_copy_mode_position;
#[cfg_attr(windows, allow(unused_imports))]
pub(crate) use display_panes::{
    display_pane_targets, display_panes_label_count, render_display_panes_clear,
    render_display_panes_clear_with_base, render_display_panes_overlay,
};
pub(crate) use format_draw::{
    format_draw_content_width, format_draw_line, render_formatted_line,
    render_formatted_line_segment, write_formatted_cells, FormattedLine,
};
#[allow(unused_imports)]
pub(crate) use overlay::{
    render_menu_overlay, render_popup_overlay, resolve_overlay_rect, status_line_layout,
    MenuRenderItem, MenuRenderSpec, OverlayMousePosition, OverlayPositionContext, OverlayRect,
    PopupContent, PopupRenderSpec,
};
pub(crate) use pane_delta::{
    PaneRenderDelta, PaneRenderDeltaFrame, PaneRenderInputs, PaneRenderSnapshot,
};
pub(crate) use pane_row::truncate_rendered_pane_line;
pub(crate) use pane_screen::{
    render_copy_mode_pane_screen, render_copy_mode_pane_screen_preserving_prompt_cursor,
    render_pane_screen, render_pane_screen_preserving_prompt_cursor,
};
pub(crate) use popup_cursor::{render_popup_cursor, PopupCursor};
use projection::{ProjectedPaneScrollbarContext, TerminalSceneProjection};
mod pane_palette;
#[cfg(test)]
use status::status_bar_runs;
use status::{
    format_status_message_line, prompt_status_runs, render_status_bar, sanitize_status_text,
    status_bar_lines, status_message_y, status_runs_width, StatusBarRenderRequest,
};
pub(crate) use status::{render_prompt, StatusGeometry};
#[cfg(feature = "web")]
pub(crate) use web_scene::{WebPaneProjectionContext, WebSceneProjection};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedPrompt {
    pub(crate) prompt: String,
    pub(crate) input: String,
    pub(crate) cursor: usize,
    pub(crate) command_prompt: bool,
    pub(crate) completion_menu: Option<RenderedCompletionMenu>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedCompletionMenu {
    pub(crate) items: Vec<MenuRenderItem>,
    pub(crate) status_lines: u16,
}

#[cfg(test)]
pub(crate) fn render(session: rmux_core::ManagedSessionView<'_>, options: &OptionStore) -> Vec<u8> {
    render_with_attached_count_and_prompt(session, options, 0, None)
}

#[allow(dead_code)]
pub(crate) fn render_with_attached_count(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    attached_count: usize,
) -> Vec<u8> {
    render_with_attached_count_and_prompt(session, options, attached_count, None)
}

pub(crate) fn render_with_attached_count_and_prompt(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    attached_count: usize,
    prompt: Option<&RenderedPrompt>,
) -> Vec<u8> {
    render_with_attached_count_prompt_and_pane_title(
        session,
        options,
        attached_count,
        StatusRenderContext {
            prompt,
            ..StatusRenderContext::default()
        },
    )
}

#[derive(Clone, Copy, Default)]
pub(crate) struct StatusRenderContext<'a> {
    pub(crate) prompt: Option<&'a RenderedPrompt>,
    pub(crate) client: Option<&'a crate::client_format::ClientFormatBindings>,
    pub(crate) pane_title: Option<&'a str>,
    pub(crate) state: Option<&'a HandlerState>,
    pub(crate) key_table: Option<&'a str>,
    pub(crate) socket_path: Option<&'a std::path::Path>,
    pub(crate) client_loop_snapshots: Option<&'a [ClientLoopSnapshot]>,
}

pub(crate) fn render_with_attached_count_prompt_and_pane_title(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    attached_count: usize,
    context: StatusRenderContext<'_>,
) -> Vec<u8> {
    #[cfg(test)]
    initial_render_observer::observe();
    let geometry = StatusGeometry::for_session(session, options);
    let mut frame = Vec::new();

    if session.window().is_zoomed() {
        frame.extend_from_slice(b"\x1b[0m\x1b[H\x1b[2J");
    }

    // The background comes first: it owns only the cells nothing else draws, so
    // the frames, the status line and the pane bodies the caller appends all
    // paint over it. A zoom clear runs before it because that clear erases the
    // margins too.
    frame.extend_from_slice(fill::render_outside_fill(session, options).as_slice());

    if !session.window().is_zoomed()
        && (session.window().pane_count() > 1 || !session.window().floating_stack().is_empty())
    {
        frame.extend_from_slice(
            render_cells(runtime_border_cells(session, options, geometry).as_slice()).as_slice(),
        );
        frame.extend_from_slice(
            render_border_status(session, options, geometry, context.state).as_slice(),
        );
    }

    frame.extend_from_slice(
        render_status_bar(StatusBarRenderRequest {
            session,
            options,
            geometry,
            attached_count,
            prompt: context.prompt,
            client: context.client,
            pane_title: context.pane_title,
            state: context.state,
            key_table: context.key_table,
            socket_path: context.socket_path,
            client_loop_snapshots: context.client_loop_snapshots,
        })
        .as_slice(),
    );
    frame
}

pub(crate) fn render_pane_border_status_lines(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    state: Option<&HandlerState>,
) -> Vec<u8> {
    let geometry = StatusGeometry::for_session(session, options);
    render_border_status(session, options, geometry, state)
}

pub(crate) fn render_pane_cursor(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    pane: &Pane,
    screen: &Screen,
) -> Vec<u8> {
    render_pane_cursor_for_view(
        session,
        options,
        pane,
        screen,
        false,
        screen.is_alternate(),
        None,
    )
}

pub(crate) fn render_copy_mode_pane_cursor(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    pane: &Pane,
    snapshot: &CopyModeRenderSnapshot,
) -> Vec<u8> {
    let line_numbers =
        copy_mode_line_numbers::layout_for_snapshot(session, options, pane, snapshot);
    render_pane_cursor_for_view(
        session,
        options,
        pane,
        &snapshot.screen,
        true,
        snapshot.alternate_on,
        line_numbers,
    )
}

fn render_pane_cursor_for_view(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    pane: &Pane,
    screen: &Screen,
    copy_mode_active: bool,
    alternate_on: bool,
    line_numbers: Option<crate::copy_mode::CopyModeLineNumberLayout>,
) -> Vec<u8> {
    let scene_projection = TerminalSceneProjection::resolve(session, options);
    let Some(projection) = scene_projection.pane_projection(
        session,
        options,
        pane,
        ProjectedPaneScrollbarContext {
            history_size: screen.history_size(),
            alternate_on,
            copy_mode_scroll_position: copy_mode_active.then_some(0),
        },
    ) else {
        return Vec::new();
    };
    let Some(pane_geometry) = projection.terminal_geometry() else {
        return Vec::new();
    };
    if pane_geometry.cols() == 0 || pane_geometry.rows() == 0 {
        return Vec::new();
    }
    let (raw_cursor_x, cursor_y) = screen.cursor_position();
    let cursor_x = line_numbers.map_or_else(
        || raw_cursor_x.min(u32::from(projection.source_width().saturating_sub(1))) as u16,
        |layout| layout.cursor_x(projection.source_width(), raw_cursor_x),
    );
    let position = projection.visible_terminal_cursor(cursor_x, cursor_y);
    let mut frame = position
        .map(|(x, y)| cursor_position_bytes(y, x))
        .unwrap_or_default();
    if screen.mode() & mode::MODE_CURSOR != 0 && position.is_some() {
        frame.extend_from_slice(b"\x1b[?25h");
    } else {
        frame.extend_from_slice(b"\x1b[?25l");
    }
    frame
}

pub(crate) fn visible_pane_terminal_geometry(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    pane: &Pane,
    alternate_on: bool,
    copy_mode_active: bool,
) -> Option<PaneGeometry> {
    TerminalSceneProjection::resolve(session, options)
        .pane_projection(
            session,
            options,
            pane,
            ProjectedPaneScrollbarContext {
                history_size: 0,
                alternate_on,
                copy_mode_scroll_position: copy_mode_active.then_some(0),
            },
        )
        .filter(|projection| !projection.spans().is_empty())
        .and_then(|projection| projection.terminal_geometry())
}

pub(crate) fn render_status_only_with_attached_count_and_prompt(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    attached_count: usize,
    context: StatusRenderContext<'_>,
) -> Vec<u8> {
    let geometry = StatusGeometry::for_session(session, options);
    render_status_bar(StatusBarRenderRequest {
        session,
        options,
        geometry,
        attached_count,
        prompt: context.prompt,
        client: context.client,
        pane_title: context.pane_title,
        state: context.state,
        key_table: context.key_table,
        socket_path: context.socket_path,
        client_loop_snapshots: context.client_loop_snapshots,
    })
}

pub(crate) fn render_status_message(
    session: rmux_core::ManagedSessionView<'_>,
    options: &OptionStore,
    message: &str,
) -> Vec<u8> {
    let geometry = StatusGeometry::for_session(session, options);
    let Some(status_y) = status_message_y(session, options, geometry) else {
        return Vec::new();
    };
    let width = usize::from(geometry.terminal_size.cols);
    if width == 0 {
        return Vec::new();
    }

    let line = format_status_message_line(session, options, width, message, false);
    let mut frame = Vec::new();
    render_formatted_line(&mut frame, 0, status_y, &line);
    frame
}

fn cursor_position_bytes(y: u16, x: u16) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(16);
    push_cursor_position_bytes(&mut bytes, y, x);
    bytes
}

fn replace_cursor_position_bytes(bytes: &mut Vec<u8>, y: u16, x: u16) {
    bytes.clear();
    push_cursor_position_bytes(bytes, y, x);
}

fn push_cursor_position_bytes(bytes: &mut Vec<u8>, y: u16, x: u16) {
    bytes.extend_from_slice(b"\x1b[");
    push_u16_decimal(bytes, y.saturating_add(1));
    bytes.push(b';');
    push_u16_decimal(bytes, x.saturating_add(1));
    bytes.push(b'H');
}

fn push_u16_decimal(bytes: &mut Vec<u8>, value: u16) {
    let mut scratch = [0_u8; 5];
    let mut remaining = value;
    let mut index = scratch.len();
    loop {
        index -= 1;
        scratch[index] = b'0' + u8::try_from(remaining % 10).expect("digit fits in u8");
        remaining /= 10;
        if remaining == 0 {
            break;
        }
    }
    bytes.extend_from_slice(&scratch[index..]);
}

fn parse_standalone_style(value: Option<&str>) -> Style {
    let Some(value) = value else {
        return Style::default();
    };
    Style::parse(value).unwrap_or_default()
}

fn apply_style_overlay(base: &Style, value: Option<&str>) -> Style {
    let Some(value) = value else {
        return base.clone();
    };
    base.overlaid(value).unwrap_or_else(|_| base.clone())
}

fn apply_runtime_style_overlay(
    base: &Style,
    value: Option<&str>,
    runtime: &RuntimeFormatContext<'_>,
) -> Style {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return base.clone();
    };
    let expanded = render_runtime_template(value, runtime, true);
    base.overlaid(&expanded).unwrap_or_else(|_| base.clone())
}

fn push_range(
    ranges: &mut Vec<crate::status_ranges::StatusRange>,
    start: usize,
    end: usize,
    kind: crate::status_ranges::StatusRangeType,
) {
    if start > end {
        return;
    }
    let Ok(start) = u16::try_from(start) else {
        return;
    };
    let Ok(end) = u16::try_from(end) else {
        return;
    };
    ranges.push(crate::status_ranges::StatusRange {
        line: 0,
        x: start..=end,
        kind,
    });
}

pub(super) fn parse_option_colour(value: Option<&str>) -> Option<Colour> {
    value.and_then(|s| parse_colour(s).ok())
}

fn colour_inherits_base(colour: Colour) -> bool {
    matches!(colour, COLOUR_DEFAULT | COLOUR_TERMINAL)
}

fn colour_is_unset(colour: Colour) -> bool {
    matches!(colour, COLOUR_DEFAULT | COLOUR_TERMINAL | COLOUR_NONE)
}

pub(crate) fn style_sgr_bytes(style: &Style, use_fill_background: bool) -> Vec<u8> {
    let mut params = Vec::new();
    for code in attr_sgr_codes(style.cell.attr) {
        params.push(sgr_code_text(code));
    }
    if !colour_is_unset(style.cell.fg) {
        push_colour_parameter(&mut params, foreground_sgr_parameter(style.cell.fg));
    }
    let background = effective_background(style, use_fill_background);
    if !colour_is_unset(background) {
        push_colour_parameter(&mut params, background_sgr_parameter(background));
    }
    if !colour_is_unset(style.cell.us) {
        push_colour_parameter(&mut params, underline_sgr_parameter(style.cell.us));
    }
    if params.is_empty() {
        return b"\x1b[0m".to_vec();
    }
    if style_requires_reset_prefix(style) {
        params.insert(0, "0".to_owned());
    }
    format!("\x1b[{}m", params.join(";")).into_bytes()
}

fn style_requires_reset_prefix(style: &Style) -> bool {
    style.cell.attr != 0 || !colour_is_unset(style.cell.bg) || !colour_is_unset(style.cell.us)
}

fn effective_background(style: &Style, use_fill_background: bool) -> Colour {
    if colour_is_unset(style.cell.bg) && use_fill_background && !colour_is_unset(style.fill) {
        style.fill
    } else {
        style.cell.bg
    }
}

pub(super) fn foreground_sgr_parameter(colour: Colour) -> Option<String> {
    colour_sgr_parameter(colour, ColourTarget::Foreground)
}

pub(super) fn background_sgr_parameter(colour: Colour) -> Option<String> {
    colour_sgr_parameter(colour, ColourTarget::Background)
}

fn underline_sgr_parameter(colour: Colour) -> Option<String> {
    colour_sgr_parameter(colour, ColourTarget::Underline)
}

fn colour_sgr_parameter(colour: Colour, target: ColourTarget) -> Option<String> {
    if colour == COLOUR_NONE {
        return None;
    }

    let prefix = match target {
        ColourTarget::Foreground => "38",
        ColourTarget::Background => "48",
        ColourTarget::Underline => "58",
    };
    let default = match target {
        ColourTarget::Foreground => "39",
        ColourTarget::Background => "49",
        ColourTarget::Underline => "59",
    };

    if colour & COLOUR_FLAG_256 != 0 {
        return Some(format!("{prefix};5;{}", colour & 0xff));
    }
    if colour & COLOUR_FLAG_RGB != 0 {
        let red = (colour >> 16) & 0xff;
        let green = (colour >> 8) & 0xff;
        let blue = colour & 0xff;
        return Some(format!("{prefix};2;{red};{green};{blue}"));
    }

    match target {
        ColourTarget::Foreground => match colour {
            0..=7 => Some((colour + 30).to_string()),
            90..=97 => Some(colour.to_string()),
            _ if colour_inherits_base(colour) => Some(default.to_owned()),
            _ => None,
        },
        ColourTarget::Background => match colour {
            0..=7 => Some((colour + 40).to_string()),
            90..=97 => Some((colour + 10).to_string()),
            _ if colour_inherits_base(colour) => Some(default.to_owned()),
            _ => None,
        },
        ColourTarget::Underline => match colour {
            _ if colour_inherits_base(colour) => Some(default.to_owned()),
            _ => None,
        },
    }
}

fn push_colour_parameter(params: &mut Vec<String>, parameter: Option<String>) {
    if let Some(parameter) = parameter {
        params.push(parameter);
    }
}

fn attr_sgr_codes(attr: u16) -> Vec<i32> {
    ATTR_CODES
        .iter()
        .filter_map(|(mask, code)| (attr & mask != 0).then_some(*code))
        .collect()
}

fn sgr_code_text(code: i32) -> String {
    if code < 10 {
        code.to_string()
    } else {
        format!("{}:{}", code / 10, code % 10)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]

enum ColourTarget {
    Foreground,
    Background,
    Underline,
}

const ATTR_CODES: &[(u16, i32)] = &[
    (GridAttr::BRIGHT, 1),
    (GridAttr::DIM, 2),
    (GridAttr::ITALICS, 3),
    (GridAttr::UNDERSCORE, 4),
    (GridAttr::BLINK, 5),
    (GridAttr::REVERSE, 7),
    (GridAttr::HIDDEN, 8),
    (GridAttr::STRIKETHROUGH, 9),
    (GridAttr::UNDERSCORE_2, 42),
    (GridAttr::UNDERSCORE_3, 43),
    (GridAttr::UNDERSCORE_4, 44),
    (GridAttr::UNDERSCORE_5, 45),
    (GridAttr::OVERLINE, 53),
];

#[cfg(test)]
#[path = "renderer/erase_wrap_tests.rs"]
mod erase_wrap_tests;
#[cfg(test)]
#[path = "renderer/status_justify_tests.rs"]
mod status_justify_tests;
#[cfg(test)]
#[path = "renderer/tests.rs"]
mod tests;

pub(crate) use projection::window_scene;
