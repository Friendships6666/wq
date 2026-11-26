use ropey::Rope;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
        }
    }
}

#[derive(Debug, Clone)]
struct EditOp {
    pos: usize,
    deleted: String,
    inserted: String,
    cursor_before: usize,
    anchor_before: Option<usize>,
    cursor_after: usize,
    anchor_after: Option<usize>,
}

pub struct TextBuffer {
    pub rope: Rope,
    pub cursor: usize,
    pub anchor: Option<usize>,
    pub preferred_col: Option<usize>,
    pub dirty: bool,
    pub line_ending: LineEnding,
    undo_stack: Vec<EditOp>,
    redo_stack: Vec<EditOp>,
}

impl TextBuffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            cursor: 0,
            anchor: None,
            preferred_col: None,
            dirty: false,
            line_ending: LineEnding::Lf,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn from_file(path: &Path) -> io::Result<Self> {
        let raw = fs::read_to_string(path)?;
        let line_ending = if raw.contains("\r\n") {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        };
        let normalized = if line_ending == LineEnding::Crlf {
            raw.replace("\r\n", "\n")
        } else {
            raw
        };
        Ok(Self {
            rope: Rope::from_str(&normalized),
            cursor: 0,
            anchor: None,
            preferred_col: None,
            dirty: false,
            line_ending,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        })
    }

    pub fn save_to_file(&mut self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut content = self.rope.to_string();
        if self.line_ending == LineEnding::Crlf {
            content = content.replace('\n', "\r\n");
        }
        fs::write(path, content)?;
        self.dirty = false;
        Ok(())
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn cursor_line(&self) -> usize {
        self.rope.char_to_line(self.cursor.min(self.len_chars()))
    }

    pub fn cursor_col(&self) -> usize {
        let line = self.cursor_line();
        let line_start = self.rope.line_to_char(line);
        self.cursor.saturating_sub(line_start)
    }

    /// Returns line text without trailing `\n` or `\r`.
    pub fn line_text(&self, line_idx: usize) -> String {
        if line_idx >= self.rope.len_lines() {
            return String::new();
        }
        let slice = self.rope.line(line_idx);
        let mut s = slice.to_string();
        if s.ends_with('\n') {
            s.pop();
        }
        if s.ends_with('\r') {
            s.pop();
        }
        s
    }

    pub fn line_char_len(&self, line_idx: usize) -> usize {
        if line_idx >= self.rope.len_lines() {
            return 0;
        }
        let line = self.rope.line(line_idx);
        let mut len = line.len_chars();
        if len > 0 && line.char(len - 1) == '\n' {
            len -= 1;
        }
        if len > 0 && line.char(len - 1) == '\r' {
            len -= 1;
        }
        len
    }

    pub fn line_col_to_char(&self, line_idx: usize, col: usize) -> usize {
        let clamped_line = line_idx.min(self.len_lines().saturating_sub(1));
        let start = self.rope.line_to_char(clamped_line);
        let max_col = self.line_char_len(clamped_line);
        start + col.min(max_col)
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            None
        } else if anchor < self.cursor {
            Some((anchor, self.cursor))
        } else {
            Some((self.cursor, anchor))
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        Some(self.rope.slice(start..end).to_string())
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        let len = self.len_chars();
        self.anchor = Some(0);
        self.cursor = len;
        self.preferred_col = None;
    }

    pub fn move_to(&mut self, pos: usize, extend_selection: bool) {
        let pos = pos.min(self.len_chars());
        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = pos;
    }

    pub fn move_left(&mut self, extend_selection: bool) {
        self.preferred_col = None;
        if !extend_selection && let Some((start, _)) = self.selection_range() {
            self.cursor = start;
            self.anchor = None;
            return;
        }
        let next = self.cursor.saturating_sub(1);
        self.move_to(next, extend_selection);
    }

    pub fn move_right(&mut self, extend_selection: bool) {
        self.preferred_col = None;
        if !extend_selection && let Some((_, end)) = self.selection_range() {
            self.cursor = end;
            self.anchor = None;
            return;
        }
        let next = (self.cursor + 1).min(self.len_chars());
        self.move_to(next, extend_selection);
    }

    pub fn move_up(&mut self, extend_selection: bool, lines: usize) {
        let cur_line = self.cursor_line();
        let col = self.preferred_col.unwrap_or_else(|| self.cursor_col());
        if cur_line == 0 {
            self.preferred_col = None;
            self.move_to(0, extend_selection);
            return;
        }
        let target_line = cur_line.saturating_sub(lines);
        self.preferred_col = Some(col);
        let pos = self.line_col_to_char(target_line, col);
        self.move_to(pos, extend_selection);
    }

    pub fn move_down(&mut self, extend_selection: bool, lines: usize) {
        let cur_line = self.cursor_line();
        let max_line = self.len_lines().saturating_sub(1);
        let col = self.preferred_col.unwrap_or_else(|| self.cursor_col());
        if cur_line >= max_line {
            self.preferred_col = None;
            self.move_to(self.len_chars(), extend_selection);
            return;
        }
        let target_line = (cur_line + lines).min(max_line);
        self.preferred_col = Some(col);
        let pos = self.line_col_to_char(target_line, col);
        self.move_to(pos, extend_selection);
    }

    pub fn move_home(&mut self, extend_selection: bool) {
        self.preferred_col = None;
        let line = self.cursor_line();
        let line_start = self.rope.line_to_char(line);
        let text = self.line_text(line);
        let first_non_ws = text
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .count();
        let smart_pos = line_start + first_non_ws;
        let target = if self.cursor == smart_pos || first_non_ws == text.chars().count() {
            line_start
        } else {
            smart_pos
        };
        self.move_to(target, extend_selection);
    }

    pub fn move_end(&mut self, extend_selection: bool) {
        self.preferred_col = None;
        let line = self.cursor_line();
        let pos = self.line_col_to_char(line, usize::MAX);
        self.move_to(pos, extend_selection);
    }

    pub fn move_word_left(&mut self, extend_selection: bool) {
        self.preferred_col = None;
        let pos = self.prev_word_boundary(self.cursor);
        self.move_to(pos, extend_selection);
    }

    pub fn move_word_right(&mut self, extend_selection: bool) {
        self.preferred_col = None;
        let pos = self.next_word_boundary(self.cursor);
        self.move_to(pos, extend_selection);
    }

    pub fn select_word_at(&mut self, pos: usize) {
        let pos = pos.min(self.len_chars());
        let len = self.len_chars();
        if len == 0 {
            return;
        }
        let idx = pos.min(len.saturating_sub(1));
        let ch = self.rope.char(idx);
        let class = char_class(ch);
        let mut start = idx;
        while start > 0 && char_class(self.rope.char(start - 1)) == class {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < len && char_class(self.rope.char(end)) == class {
            end += 1;
        }
        self.anchor = Some(start);
        self.cursor = end;
        self.preferred_col = None;
    }

    pub fn select_line_at(&mut self, line_idx: usize) {
        let clamped = line_idx.min(self.len_lines().saturating_sub(1));
        let start = self.rope.line_to_char(clamped);
        let end = if clamped + 1 < self.len_lines() {
            self.rope.line_to_char(clamped + 1)
        } else {
            self.len_chars()
        };
        self.anchor = Some(start);
        self.cursor = end;
        self.preferred_col = None;
    }

    pub fn insert_text(&mut self, text: &str) {
        let normalized = text.replace("\r\n", "\n");
        let cursor_before = self.cursor;
        let anchor_before = self.anchor;

        let (pos, deleted) = if let Some((start, end)) = self.selection_range() {
            let del = self.rope.slice(start..end).to_string();
            self.rope.remove(start..end);
            (start, del)
        } else {
            (self.cursor, String::new())
        };

        self.rope.insert(pos, &normalized);
        let inserted_chars = normalized.chars().count();
        self.cursor = pos + inserted_chars;
        self.anchor = None;
        self.preferred_col = None;
        self.dirty = true;

        self.push_edit(EditOp {
            pos,
            deleted,
            inserted: normalized,
            cursor_before,
            anchor_before,
            cursor_after: self.cursor,
            anchor_after: None,
        });
    }

    pub fn insert_newline(&mut self, auto_indent: bool) {
        if !auto_indent {
            self.insert_text("\n");
            return;
        }
        let line_idx = self.cursor_line();
        let line = self.line_text(line_idx);
        let col = self.cursor_col();
        let indent: String = line
            .chars()
            .take(col)
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let mut s = String::with_capacity(1 + indent.len());
        s.push('\n');
        s.push_str(&indent);
        self.insert_text(&s);
    }

    pub fn backspace(&mut self) {
        self.preferred_col = None;
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let cursor_before = self.cursor;
        let pos = self.cursor - 1;
        let deleted = self.rope.slice(pos..self.cursor).to_string();
        self.rope.remove(pos..self.cursor);
        self.cursor = pos;
        self.dirty = true;

        self.push_edit(EditOp {
            pos,
            deleted,
            inserted: String::new(),
            cursor_before,
            anchor_before: None,
            cursor_after: self.cursor,
            anchor_after: None,
        });
    }

    pub fn delete_forward(&mut self) {
        self.preferred_col = None;
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        if self.cursor >= self.len_chars() {
            return;
        }
        let cursor_before = self.cursor;
        let pos = self.cursor;
        let deleted = self.rope.slice(pos..pos + 1).to_string();
        self.rope.remove(pos..pos + 1);
        self.dirty = true;

        self.push_edit(EditOp {
            pos,
            deleted,
            inserted: String::new(),
            cursor_before,
            anchor_before: None,
            cursor_after: self.cursor,
            anchor_after: None,
        });
    }

    pub fn backspace_word(&mut self) {
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        let start = self.prev_word_boundary(self.cursor);
        if start < self.cursor {
            self.delete_range(start, self.cursor);
        }
    }

    pub fn delete_word(&mut self) {
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        let end = self.next_word_boundary(self.cursor);
        if end > self.cursor {
            self.delete_range(self.cursor, end);
        }
    }

    pub fn delete_selection(&mut self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        let deleted = self.delete_range(start, end);
        Some(deleted)
    }

    fn delete_range(&mut self, start: usize, end: usize) -> String {
        let cursor_before = self.cursor;
        let anchor_before = self.anchor;
        let deleted = self.rope.slice(start..end).to_string();
        self.rope.remove(start..end);
        self.cursor = start;
        self.anchor = None;
        self.preferred_col = None;
        self.dirty = true;

        self.push_edit(EditOp {
            pos: start,
            deleted: deleted.clone(),
            inserted: String::new(),
            cursor_before,
            anchor_before,
            cursor_after: start,
            anchor_after: None,
        });
        deleted
    }

    pub fn indent(&mut self, tab_size: usize, insert_spaces: bool) {
        let indent_str = if insert_spaces {
            " ".repeat(tab_size)
        } else {
            "\t".to_string()
        };

        if let Some((start, end)) = self.selection_range() {
            let start_line = self.rope.char_to_line(start);
            let mut end_line = self.rope.char_to_line(end);
            if end > start && self.rope.line_to_char(end_line) == end {
                end_line = end_line.saturating_sub(1);
            }
            if start_line == end_line {
                self.insert_text(&indent_str);
                return;
            }
            let block_start = self.rope.line_to_char(start_line);
            let block_end = if end_line + 1 < self.len_lines() {
                self.rope.line_to_char(end_line + 1)
            } else {
                self.len_chars()
            };
            let old_text = self.rope.slice(block_start..block_end).to_string();
            let mut new_text = String::with_capacity(old_text.len() + (end_line - start_line + 1) * indent_str.len());
            for (i, line) in old_text.split_inclusive('\n').enumerate() {
                let _ = i;
                new_text.push_str(&indent_str);
                new_text.push_str(line);
            }
            let cursor_before = self.cursor;
            let anchor_before = self.anchor;
            self.rope.remove(block_start..block_end);
            self.rope.insert(block_start, &new_text);
            let new_end = block_start + new_text.chars().count();
            self.anchor = Some(block_start);
            self.cursor = new_end;
            self.dirty = true;
            self.push_edit(EditOp {
                pos: block_start,
                deleted: old_text,
                inserted: new_text,
                cursor_before,
                anchor_before,
                cursor_after: self.cursor,
                anchor_after: self.anchor,
            });
        } else {
            self.insert_text(&indent_str);
        }
    }

    pub fn unindent(&mut self, tab_size: usize) {
        let (start_line, end_line) = if let Some((start, end)) = self.selection_range() {
            let sl = self.rope.char_to_line(start);
            let mut el = self.rope.char_to_line(end);
            if end > start && self.rope.line_to_char(el) == end {
                el = el.saturating_sub(1);
            }
            (sl, el)
        } else {
            let l = self.cursor_line();
            (l, l)
        };

        let block_start = self.rope.line_to_char(start_line);
        let block_end = if end_line + 1 < self.len_lines() {
            self.rope.line_to_char(end_line + 1)
        } else {
            self.len_chars()
        };
        let old_text = self.rope.slice(block_start..block_end).to_string();
        let mut new_text = String::with_capacity(old_text.len());
        let mut changed = false;

        for line in old_text.split_inclusive('\n') {
            if let Some(rest) = line.strip_prefix('\t') {
                new_text.push_str(rest);
                changed = true;
            } else {
                let spaces = line.bytes().take(tab_size).take_while(|b| *b == b' ').count();
                if spaces > 0 {
                    new_text.push_str(&line[spaces..]);
                    changed = true;
                } else {
                    new_text.push_str(line);
                }
            }
        }

        if !changed {
            return;
        }

        let cursor_before = self.cursor;
        let anchor_before = self.anchor;
        self.rope.remove(block_start..block_end);
        self.rope.insert(block_start, &new_text);
        let new_end = block_start + new_text.chars().count();
        if start_line == end_line && anchor_before.is_none() {
            let removed = old_text.chars().count().saturating_sub(new_text.chars().count());
            self.cursor = cursor_before.saturating_sub(removed).max(block_start);
            self.anchor = None;
        } else {
            self.anchor = Some(block_start);
            self.cursor = new_end;
        }
        self.dirty = true;
        self.push_edit(EditOp {
            pos: block_start,
            deleted: old_text,
            inserted: new_text,
            cursor_before,
            anchor_before,
            cursor_after: self.cursor,
            anchor_after: self.anchor,
        });
    }

    pub fn undo(&mut self) -> bool {
        let Some(op) = self.undo_stack.pop() else {
            return false;
        };
        let ins_chars = op.inserted.chars().count();
        if ins_chars > 0 {
            self.rope.remove(op.pos..op.pos + ins_chars);
        }
        if !op.deleted.is_empty() {
            self.rope.insert(op.pos, &op.deleted);
        }
        self.cursor = op.cursor_before.min(self.len_chars());
        self.anchor = op.anchor_before.map(|a| a.min(self.len_chars()));
        self.preferred_col = None;
        self.dirty = true;
        self.redo_stack.push(op);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(op) = self.redo_stack.pop() else {
            return false;
        };
        let del_chars = op.deleted.chars().count();
        if del_chars > 0 {
            self.rope.remove(op.pos..op.pos + del_chars);
        }
        if !op.inserted.is_empty() {
            self.rope.insert(op.pos, &op.inserted);
        }
        self.cursor = op.cursor_after.min(self.len_chars());
        self.anchor = op.anchor_after.map(|a| a.min(self.len_chars()));
        self.preferred_col = None;
        self.dirty = true;
        self.undo_stack.push(op);
        true
    }

    pub fn find_next(&mut self, query: &str, forward: bool) -> bool {
        if query.is_empty() {
            return false;
        }
        let haystack = self.rope.to_string();
        let needle_lower = query.to_lowercase();
        let hay_lower = haystack.to_lowercase();

        let cursor_byte = self.rope.char_to_byte(self.cursor.min(self.len_chars()));
        let query_char_len = query.chars().count();

        if forward {
            let start_byte = if let Some((_, end)) = self.selection_range() {
                self.rope.char_to_byte(end)
            } else {
                cursor_byte
            };
            let found = hay_lower[start_byte..]
                .find(&needle_lower)
                .map(|idx| start_byte + idx)
                .or_else(|| hay_lower[..start_byte].find(&needle_lower));

            if let Some(byte_idx) = found {
                let char_start = self.rope.byte_to_char(byte_idx);
                self.anchor = Some(char_start);
                self.cursor = (char_start + query_char_len).min(self.len_chars());
                return true;
            }
        } else {
            let end_byte = if let Some((start, _)) = self.selection_range() {
                self.rope.char_to_byte(start)
            } else {
                cursor_byte
            };
            let found = hay_lower[..end_byte]
                .rfind(&needle_lower)
                .or_else(|| hay_lower[end_byte..].rfind(&needle_lower).map(|i| end_byte + i));

            if let Some(byte_idx) = found {
                let char_start = self.rope.byte_to_char(byte_idx);
                self.anchor = Some(char_start);
                self.cursor = (char_start + query_char_len).min(self.len_chars());
                return true;
            }
        }
        false
    }

    fn push_edit(&mut self, op: EditOp) {
        self.redo_stack.clear();
        // Merge consecutive single-character typing into one undo step
        if let Some(last) = self.undo_stack.last_mut()
            && last.deleted.is_empty()
            && op.deleted.is_empty()
            && last.inserted.chars().count() < 32
            && op.inserted.chars().count() == 1
            && op.inserted != "\n"
            && last.inserted != "\n"
            && op.pos == last.pos + last.inserted.chars().count()
        {
            last.inserted.push_str(&op.inserted);
            last.cursor_after = op.cursor_after;
            last.anchor_after = op.anchor_after;
            return;
        }
        self.undo_stack.push(op);
    }

    fn prev_word_boundary(&self, pos: usize) -> usize {
        let mut i = pos.min(self.len_chars());
        if i == 0 {
            return 0;
        }
        while i > 0 && self.rope.char(i - 1).is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            return 0;
        }
        let cls = char_class(self.rope.char(i - 1));
        while i > 0 && char_class(self.rope.char(i - 1)) == cls {
            i -= 1;
        }
        i
    }

    fn next_word_boundary(&self, pos: usize) -> usize {
        let len = self.len_chars();
        let mut i = pos.min(len);
        if i >= len {
            return len;
        }
        let cls = char_class(self.rope.char(i));
        while i < len && char_class(self.rope.char(i)) == cls {
            i += 1;
        }
        while i < len && self.rope.char(i).is_whitespace() {
            i += 1;
        }
        i
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punct
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_undo_redo() {
        let mut buf = TextBuffer::new();
        buf.insert_text("hello");
        buf.insert_text(" world");
        assert_eq!(buf.rope.to_string(), "hello world");
        assert!(buf.undo());
        assert_eq!(buf.rope.to_string(), "hello");
        assert!(buf.redo());
        assert_eq!(buf.rope.to_string(), "hello world");
    }

    #[test]
    fn selection_and_find() {
        let mut buf = TextBuffer::new();
        buf.insert_text("foo bar foo");
        buf.cursor = 0;
        assert!(buf.find_next("foo", true));
        assert_eq!(buf.selection_range(), Some((0, 3)));
        assert!(buf.find_next("foo", true));
        assert_eq!(buf.selection_range(), Some((8, 11)));
    }
}
