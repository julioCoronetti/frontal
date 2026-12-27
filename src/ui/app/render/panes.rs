use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui::Frame;

use crate::core::backend::CompactPolicy;
use crate::core::model_spec::{format_compact_tokens, ContextSemaphore};
use crate::ui::app::render::semaphore_color;
use crate::ui::app::App;
use crate::ui::tab::{TabState, TurnState};
use crate::ui::theme::{ACCENT_PRIMARY, BG_SIDEBAR, TEXT_INTERRUPT_HINT, TEXT_MUTED, TEXT_PRIMARY};

fn active_turn_label(tab: &TabState) -> String {
    if matches!(tab.turn_state, TurnState::Interrupting) {
        return String::from("Interrupting...");
    }
    let st = tab.status_text.trim();
    if st == "Thinking..."
        || st == "Streaming..."
        || st == "Security confirmation required"
        || st == "Compacting conversation context..."
        || st.starts_with("Tool: ")
    {
        st.to_string()
    } else {
        String::from("Thinking...")
    }
}

fn build_turn_indicator_line(
    status_margin: &'static str,
    spinner_char: &str,
    label: &str,
    armed_interrupt: bool,
    avail_width: usize,
) -> Line<'static> {
    let mut spans = Vec::new();
    if !status_margin.is_empty() {
        spans.push(Span::raw(status_margin));
    }
    spans.push(Span::styled(
        format!("{} ", spinner_char),
        Style::default()
            .fg(ACCENT_PRIMARY)
            .add_modifier(Modifier::BOLD),
    ));
    let label_style = Style::default().fg(TEXT_PRIMARY);
    if armed_interrupt {
        let label_w = label.chars().count();
        let full_min_w = status_margin.chars().count() + 2 + label_w + 2 + 22;
        if avail_width >= full_min_w {
            spans.push(Span::styled(label.to_string(), label_style));
            spans.push(Span::raw("  "));
            spans.push(Span::styled(
                "esc again to interrupt",
                Style::default()
                    .fg(TEXT_INTERRUPT_HINT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if avail_width >= 26 {
            spans.push(Span::styled(
                "esc again to interrupt",
                Style::default()
                    .fg(TEXT_INTERRUPT_HINT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(
                "esc×2",
                Style::default()
                    .fg(TEXT_INTERRUPT_HINT)
                    .add_modifier(Modifier::BOLD),
            ));
        }
    } else {
        spans.push(Span::styled(label.to_string(), label_style));
    }
    Line::from(spans)
}

impl App {
    pub(crate) fn render_chat(
        &mut self,
        frame: &mut Frame,
        chat_area: Rect,
        is_welcome: bool,
        spinner_char: &str,
    ) {
        if is_welcome {
            self.render_welcome_compact(frame, chat_area);
        } else {
            let tab = self.active_tab_mut();
            let total_lines = tab.cache.ensure_visual_lines(chat_area.width);
            let queued_count = tab.queued_prompts.len();
            let armed_interrupt = tab.is_interrupt_armed();
            let show_turn_indicator =
                tab.is_turn_active() || armed_interrupt || tab.is_compacting();
            let turn_label = if show_turn_indicator {
                active_turn_label(tab)
            } else {
                String::new()
            };
            let total_with_spinner = total_lines
                + if show_turn_indicator { 1 } else { 0 }
                + if queued_count > 0 { 1 } else { 0 };
            tab.viewport
                .sync_dimensions(total_with_spinner, chat_area.height as usize);
            let mut visible_lines = tab.viewport.visible_slice(&tab.cache);
            let offset = tab.viewport.effective_offset();
            let visible_end = offset.saturating_add(chat_area.height as usize);
            let mut next_footer_abs = total_lines;
            let mut pin_turn_indicator = false;

            let status_margin = if chat_area.width > 4 { "  " } else { "" };
            if show_turn_indicator {
                let spinner_abs = next_footer_abs;
                next_footer_abs += 1;
                if spinner_abs >= offset && spinner_abs < visible_end {
                    visible_lines.push(build_turn_indicator_line(
                        status_margin,
                        spinner_char,
                        &turn_label,
                        armed_interrupt,
                        chat_area.width as usize,
                    ));
                } else if spinner_abs >= visible_end {
                    pin_turn_indicator = true;
                }
            }

            if queued_count > 0 {
                let queued_abs = next_footer_abs;
                if queued_abs >= offset && queued_abs < visible_end {
                    let mut spans = Vec::new();
                    if !status_margin.is_empty() {
                        spans.push(Span::raw(status_margin));
                    }
                    spans.push(Span::styled("⏳ ", Style::default().fg(ACCENT_PRIMARY)));
                    spans.push(Span::styled(
                        format!("Queued ({} pending)...", queued_count),
                        Style::default()
                            .fg(TEXT_MUTED)
                            .add_modifier(Modifier::ITALIC),
                    ));
                    visible_lines.push(Line::from(spans));
                }
            }

            frame.render_widget(Clear, chat_area);
            let viewport_widget = Paragraph::new(visible_lines);
            frame.render_widget(viewport_widget, chat_area);

            let show_scroll_pill = !self.active_tab().viewport.is_anchored()
                && self.active_tab().viewport.total_lines()
                    > self.active_tab().viewport.viewport_height();

            if pin_turn_indicator && chat_area.height > 0 {
                let scroll_pill_w = if show_scroll_pill {
                    20u16.min(chat_area.width).saturating_add(2)
                } else {
                    0
                };
                let avail_w = chat_area.width.saturating_sub(scroll_pill_w);
                if avail_w >= 6 {
                    let pin_rect = Rect {
                        x: chat_area.x,
                        y: chat_area
                            .y
                            .saturating_add(chat_area.height.saturating_sub(1)),
                        width: avail_w,
                        height: 1,
                    };
                    let pin_line = build_turn_indicator_line(
                        status_margin,
                        spinner_char,
                        &turn_label,
                        armed_interrupt,
                        avail_w as usize,
                    );
                    frame.render_widget(Clear, pin_rect);
                    frame.render_widget(Paragraph::new(pin_line), pin_rect);
                }
            }

            if show_scroll_pill {
                let indicator_w = 20u16.min(chat_area.width);
                let indicator_rect = Rect {
                    x: chat_area
                        .x
                        .saturating_add(chat_area.width.saturating_sub(indicator_w + 1)),
                    y: chat_area
                        .y
                        .saturating_add(chat_area.height.saturating_sub(1)),
                    width: indicator_w,
                    height: 1,
                };
                let indicator_widget = Paragraph::new(Line::from(vec![Span::styled(
                    " ▼ Scroll to bottom ",
                    Style::default()
                        .bg(ACCENT_PRIMARY)
                        .fg(TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                )]));
                frame.render_widget(Clear, indicator_rect);
                frame.render_widget(indicator_widget, indicator_rect);
            }
        }
    }

    pub(crate) fn render_sidebar(&self, frame: &mut Frame, sb_area: Rect) {
        if sb_area.width == 0 || sb_area.height == 0 {
            return;
        }
        frame.render_widget(
            Block::default().style(Style::default().bg(BG_SIDEBAR)),
            sb_area,
        );
        let used_tokens = self
            .active_tab()
            .last_turn_usage
            .as_ref()
            .map(|usage| usage.effective_total())
            .unwrap_or(0);
        let spec = self.active_model_spec();
        let bar_style = Style::default()
            .fg(ACCENT_PRIMARY)
            .bg(BG_SIDEBAR)
            .add_modifier(Modifier::BOLD);
        let mut sb_lines = vec![
            Line::from(vec![Span::styled("▌", bar_style)]),
            sidebar_line("Context", TEXT_PRIMARY, true, bar_style),
            sidebar_line(
                &format!("{} tokens", format_token_count(used_tokens)),
                TEXT_MUTED,
                false,
                bar_style,
            ),
        ];
        match (spec.occupancy_pct(used_tokens), spec.semaphore(used_tokens)) {
            (Some(pct), Some(sem)) => {
                let summary = match spec.usable() {
                    Some(usable) => format!(
                        " {:.0}% used ({}/{})",
                        pct,
                        format_compact_tokens(used_tokens),
                        format_compact_tokens(usable)
                    ),
                    None => format!(" {:.0}% used", pct),
                };
                sb_lines.push(Line::from(vec![
                    Span::styled("▌", bar_style),
                    Span::styled(" ", Style::default().bg(BG_SIDEBAR)),
                    Span::styled(
                        "●",
                        Style::default().fg(semaphore_color(sem)).bg(BG_SIDEBAR),
                    ),
                    Span::styled(summary, Style::default().fg(TEXT_MUTED).bg(BG_SIDEBAR)),
                ]));
                if sem == ContextSemaphore::Red {
                    let hint = match self.active_tab().backend.descriptor().compact_policy {
                        CompactPolicy::ManualRespawn => "Run /compact",
                        CompactPolicy::AutoManaged(_) => "Auto-compact near",
                    };
                    sb_lines.push(sidebar_line(hint, semaphore_color(sem), true, bar_style));
                }
            }
            _ => {
                sb_lines.push(sidebar_line("window unknown", TEXT_MUTED, false, bar_style));
                if self.model_catalog_error.is_some() {
                    sb_lines.push(sidebar_line(
                        "catalog unavailable",
                        TEXT_MUTED,
                        false,
                        bar_style,
                    ));
                }
            }
        }
        while sb_lines.len() < sb_area.height as usize {
            sb_lines.push(Line::from(vec![Span::styled("▌", bar_style)]));
        }
        frame.render_widget(Paragraph::new(sb_lines), sb_area);
    }
}

fn sidebar_line(text: &str, color: Color, bold: bool, bar_style: Style) -> Line<'static> {
    let mut text_style = Style::default().fg(color).bg(BG_SIDEBAR);
    if bold {
        text_style = text_style.add_modifier(Modifier::BOLD);
    }
    Line::from(vec![
        Span::styled("▌", bar_style),
        Span::raw(" "),
        Span::styled(text.to_string(), text_style),
    ])
}

fn format_token_count(value: u64) -> String {
    let digits = value.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}
