use crate::config::parse_hex_color;
use crate::editor::{Editor, PromptMode, ViewportLayout, char_display_width};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

pub fn render(frame: &mut Frame, editor: &mut Editor) {
    let area = frame.area();
    if area.width < 4 || area.height < 2 {
        return;
    }

    let transparent_cells = editor.config.uses_transparent_cells(editor.has_wallpaper);
    let base_bg = if transparent_cells {
        Color::Reset
    } else {
        parse_hex_color(&editor.config.background.color).unwrap_or(Color::Black)
    };

    let fg_color = parse_hex_color(&editor.config.theme.foreground).unwrap_or(Color::White);
    let line_num_color =
        parse_hex_color(&editor.config.theme.line_number).unwrap_or(Color::DarkGray);
    let active_line_num_color =
        parse_hex_color(&editor.config.theme.active_line_number).unwrap_or(Color::Gray);
    let selection_bg =
        parse_hex_color(&editor.config.theme.selection_bg).unwrap_or(Color::Rgb(38, 79, 120));
    let current_line_bg =
        parse_hex_color(&editor.config.theme.current_line_bg).unwrap_or(Color::Rgb(22, 27, 34));
    let status_fg = parse_hex_color(&editor.config.theme.status_fg).unwrap_or(Color::Gray);
    let status_bg = if transparent_cells {
        Color::Reset
    } else {
        parse_hex_color(&editor.config.theme.status_bg).unwrap_or(Color::Rgb(17, 21, 28))
    };
    let accent_color = parse_hex_color(&editor.config.theme.accent).unwrap_or(Color::Blue);
    let border_color = parse_hex_color(&editor.config.theme.border).unwrap_or(Color::DarkGray);

    // Fill background when opaque
    if !transparent_cells {
        frame.render_widget(
            Block::default().style(Style::default().bg(base_bg).fg(fg_color)),
            area,
        );
    }

    let prompt_rows = if editor.prompt != PromptMode::None { 1 } else { 0 };
    let status_rows = 1u16;
    let text_height = area.height.saturating_sub(status_rows + prompt_rows);

    let total_lines = editor.buffer.len_lines();
    let gutter_width = if editor.config.editor.line_numbers {
        let digits = total_lines.max(1).ilog10() as u16 + 1;
        digits.max(3) + 3 // " 123 │ "
    } else {
        1
    };

    let text_x = area.x + gutter_width;
    let text_width = area.width.saturating_sub(gutter_width);

    editor.layout = ViewportLayout {
        text_x,
        text_y: area.y,
        text_width,
        text_height,
    };

    let cur_line = editor.buffer.cursor_line();
    let selection = editor.buffer.selection_range();
    let tab_size = editor.config.editor.tab_size.max(1);

    let mut lines_out: Vec<Line> = Vec::with_capacity(text_height as usize);
    for row_idx in 0..text_height as usize {
        let line_idx = editor.scroll_row + row_idx;
        let is_active_line = line_idx == cur_line;
        let row_bg = if is_active_line && !transparent_cells {
            current_line_bg
        } else {
            base_bg
        };

        let mut spans: Vec<Span> = Vec::new();

        // Gutter
        if editor.config.editor.line_numbers {
            let digits = (gutter_width - 3) as usize;
            if line_idx < total_lines {
                let num_str = format!(" {:>width$} ", line_idx + 1, width = digits);
                let num_style = if is_active_line {
                    Style::default()
                        .fg(active_line_num_color)
                        .bg(row_bg)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(line_num_color).bg(row_bg)
                };
                spans.push(Span::styled(num_str, num_style));
                spans.push(Span::styled(
                    "│",
                    Style::default().fg(border_color).bg(row_bg),
                ));
            } else {
                let empty_num = format!(" {:>width$} ", "~", width = digits);
                spans.push(Span::styled(
                    empty_num,
                    Style::default().fg(line_num_color).bg(base_bg),
                ));
                spans.push(Span::styled(
                    " ",
                    Style::default().fg(border_color).bg(base_bg),
                ));
            }
        } else {
            spans.push(Span::styled(" ", Style::default().bg(row_bg)));
        }

        // Line content
        if line_idx < total_lines {
            let line_start_char = editor.buffer.rope.line_to_char(line_idx);
            let line_text = editor.buffer.line_text(line_idx);
            let mut visual_x = 0usize;
            let view_start = editor.scroll_col;
            let view_end = editor.scroll_col + text_width as usize;

            let mut seg_text = String::new();
            let mut seg_selected = false;
            let mut seg_started = false;

            for (char_offset, ch) in line_text.chars().enumerate() {
                let abs_char = line_start_char + char_offset;
                let w = char_display_width(ch, visual_x, tab_size);
                let next_x = visual_x + w;

                if next_x > view_start && visual_x < view_end {
                    let is_sel = selection
                        .map(|(s, e)| abs_char >= s && abs_char < e)
                        .unwrap_or(false);

                    if seg_started && is_sel != seg_selected {
                        let style = if seg_selected {
                            Style::default().fg(fg_color).bg(selection_bg)
                        } else {
                            Style::default().fg(fg_color).bg(row_bg)
                        };
                        spans.push(Span::styled(std::mem::take(&mut seg_text), style));
                    }
                    seg_selected = is_sel;
                    seg_started = true;

                    if ch == '\t' {
                        let spaces = w.min(view_end.saturating_sub(visual_x));
                        for _ in 0..spaces {
                            seg_text.push(' ');
                        }
                    } else if visual_x >= view_start {
                        seg_text.push(ch);
                    }
                }

                visual_x = next_x;
                if visual_x >= view_end {
                    break;
                }
            }

            if !seg_text.is_empty() {
                let style = if seg_selected {
                    Style::default().fg(fg_color).bg(selection_bg)
                } else {
                    Style::default().fg(fg_color).bg(row_bg)
                };
                spans.push(Span::styled(seg_text, style));
            }

            // Highlight newline selection at end of line
            let line_end_char = line_start_char + line_text.chars().count();
            let eol_selected = selection
                .map(|(s, e)| line_end_char >= s && line_end_char < e)
                .unwrap_or(false);
            if eol_selected && visual_x >= view_start && visual_x < view_end {
                spans.push(Span::styled(
                    " ",
                    Style::default().fg(fg_color).bg(selection_bg),
                ));
            }
        }

        lines_out.push(Line::from(spans));
    }

    let text_area = Rect::new(area.x, area.y, area.width, text_height);
    frame.render_widget(Paragraph::new(lines_out), text_area);

    // Optional prompt bar above status bar
    if prompt_rows > 0 {
        let prompt_area = Rect::new(area.x, area.y + text_height, area.width, 1);
        let prompt_line = match &editor.prompt {
            PromptMode::Find { query } => Line::from(vec![
                Span::styled(
                    " Find: ",
                    Style::default()
                        .fg(accent_color)
                        .bg(status_bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(query.as_str(), Style::default().fg(fg_color).bg(status_bg)),
                Span::styled(
                    "  (Enter: next, Shift+Enter: prev, Esc: close)",
                    Style::default().fg(line_num_color).bg(status_bg),
                ),
            ]),
            PromptMode::SaveAs { input } => Line::from(vec![
                Span::styled(
                    " Save As: ",
                    Style::default()
                        .fg(accent_color)
                        .bg(status_bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(input.as_str(), Style::default().fg(fg_color).bg(status_bg)),
                Span::styled(
                    "  (Enter: save, Esc: cancel)",
                    Style::default().fg(line_num_color).bg(status_bg),
                ),
            ]),
            PromptMode::GoToLine { input } => Line::from(vec![
                Span::styled(
                    " Go to Line: ",
                    Style::default()
                        .fg(accent_color)
                        .bg(status_bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(input.as_str(), Style::default().fg(fg_color).bg(status_bg)),
                Span::styled(
                    "  (Enter: jump, Esc: cancel)",
                    Style::default().fg(line_num_color).bg(status_bg),
                ),
            ]),
            PromptMode::ConfirmClose => Line::from(vec![
                Span::styled(
                    " Unsaved changes! ",
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(status_bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "[S] Save & Quit   [D] Discard & Quit   [Esc] Cancel",
                    Style::default().fg(fg_color).bg(status_bg),
                ),
            ]),
            PromptMode::None => Line::default(),
        };
        frame.render_widget(
            Paragraph::new(prompt_line).style(Style::default().bg(status_bg)),
            prompt_area,
        );
    }

    // Minimalist bottom status bar
    let status_area = Rect::new(area.x, area.y + text_height + prompt_rows, area.width, 1);
    let file_label = editor
        .file_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled".to_string());
    let dirty_dot = if editor.buffer.dirty { " ●" } else { "" };

    let cur_col_1 = editor.cursor_visual_col() + 1;
    let cur_line_1 = cur_line + 1;
    let sel_info = if let Some((s, e)) = editor.buffer.selection_range() {
        format!("  ({} sel)", e - s)
    } else {
        String::new()
    };

    let right_text = format!(
        "Ln {}, Col {}{}  {}  UTF-8 ",
        cur_line_1,
        cur_col_1,
        sel_info,
        editor.buffer.line_ending.label()
    );

    let mid_text = if let Some(msg) = editor.active_status() {
        format!("  {}", msg.text)
    } else {
        "  Ctrl+S Save · Ctrl+F Find · Ctrl+D Close".to_string()
    };

    let left_len = file_label.chars().count() + dirty_dot.chars().count() + 2;
    let right_len = right_text.chars().count();
    let avail_mid = (area.width as usize).saturating_sub(left_len + right_len);
    let clipped_mid: String = mid_text.chars().take(avail_mid).collect();
    let pad_len = (area.width as usize).saturating_sub(left_len + clipped_mid.chars().count() + right_len);

    let mid_style = if let Some(msg) = editor.active_status() {
        if msg.is_error {
            Style::default().fg(Color::Red).bg(status_bg)
        } else {
            Style::default().fg(accent_color).bg(status_bg)
        }
    } else {
        Style::default().fg(line_num_color).bg(status_bg)
    };

    let status_line = Line::from(vec![
        Span::styled(
            format!(" {}", file_label),
            Style::default()
                .fg(fg_color)
                .bg(status_bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{} ", dirty_dot),
            Style::default().fg(accent_color).bg(status_bg),
        ),
        Span::styled(clipped_mid, mid_style),
        Span::styled(" ".repeat(pad_len), Style::default().bg(status_bg)),
        Span::styled(right_text, Style::default().fg(status_fg).bg(status_bg)),
    ]);

    frame.render_widget(
        Paragraph::new(status_line).style(Style::default().bg(status_bg)),
        status_area,
    );

    // Hardware cursor positioning
    if editor.prompt == PromptMode::None {
        let cursor_vis_x = editor.cursor_visual_col();
        if cur_line >= editor.scroll_row
            && cur_line < editor.scroll_row + text_height as usize
            && cursor_vis_x >= editor.scroll_col
            && cursor_vis_x <= editor.scroll_col + text_width as usize
        {
            let cx = text_x + (cursor_vis_x - editor.scroll_col) as u16;
            let cy = area.y + (cur_line - editor.scroll_row) as u16;
            if cx < area.x + area.width && cy < area.y + text_height {
                frame.set_cursor_position((cx, cy));
            }
        }
    }
}
