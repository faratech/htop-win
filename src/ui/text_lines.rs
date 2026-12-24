//! The text of a dialog, in buffers kept from frame to frame: drawing the same
//! dialog again does not touch the heap.

use std::cell::RefCell;
use std::fmt::{Display, Write as _};
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::text_pool::{pooled_spans, recycle_span_vec};
use crate::terminal::{Buffer, Span, Style};

thread_local! {
    /// Recycled, empty texts.
    static POOL: RefCell<Vec<TextLines>> = const { RefCell::new(Vec::new()) };
}

/// Do not keep the buffer of an unusually long text.
const MAX_KEPT_TEXT: usize = 64 * 1024;

/// Lines of styled text.
#[derive(Default)]
pub(super) struct TextLines {
    text: String,
    /// Where each span is in `text`.
    spans: Vec<(Range<usize>, Style)>,
    /// Where each line ends in `spans`.
    lines: Vec<usize>,
}

impl TextLines {
    /// An empty text, in recycled buffers if there are any.
    pub fn take() -> Self {
        POOL.with(|pool| pool.borrow_mut().pop().unwrap_or_default())
    }

    /// Keep the buffers for the next [`take`](Self::take).
    pub fn recycle(mut self) {
        if self.text.capacity() <= MAX_KEPT_TEXT {
            self.text.clear();
            self.spans.clear();
            self.lines.clear();
            POOL.with(|pool| pool.borrow_mut().push(self));
        }
    }

    /// Add `text` to the current line.
    pub fn push(&mut self, style: Style, text: impl Display) {
        let range = self.write(text);
        self.spans.push((range, style));
    }

    /// End the current line.
    pub fn end(&mut self) {
        self.lines.push(self.spans.len());
    }

    /// Add a line that is `text`.
    pub fn line(&mut self, style: Style, text: impl Display) {
        self.push(style, text);
        self.end();
    }

    /// Add the lines of `text`, each wrapped to `width` cells.
    pub fn wrapped(&mut self, style: Style, text: impl Display, width: usize) {
        let range = self.write(text);
        let Self { text, spans, lines } = self;
        for line in text[range].lines() {
            wrap_text(line, width, |indent, part| {
                spans.push((range_in(text, indent), style));
                spans.push((range_in(text, part), style));
                lines.push(spans.len());
            });
        }
    }

    /// Add `text` as one line wrapped to `width` cells, with `prefix` before
    /// each part.
    pub fn wrapped_line(&mut self, style: Style, prefix: &str, text: &str, width: usize) {
        let prefix = self.write(prefix);
        let range = self.write(text);
        let Self { text, spans, lines } = self;
        wrap_text(&text[range], width, |indent, part| {
            spans.push((prefix.clone(), style));
            spans.push((range_in(text, indent), style));
            spans.push((range_in(text, part), style));
            lines.push(spans.len());
        });
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Cells taken by the widest of the lines numbered `range`.
    pub fn width(&self, range: Range<usize>) -> usize {
        range
            .map(|line| self.spans(line).map(|(text, _)| text.width()).sum())
            .max()
            .unwrap_or(0)
    }

    /// Write line `index` at `x`, `y`, in at most `width` cells.
    pub fn paint(&self, buf: &mut Buffer, index: usize, x: u16, y: u16, width: u16) {
        let mut spans = pooled_spans();
        spans.extend(
            self.spans(index)
                .map(|(text, style)| Span::styled(text, style)),
        );
        buf.set_spans(x, y, &spans, Style::default(), width);
        recycle_span_vec(spans);
    }

    fn spans(&self, line: usize) -> impl Iterator<Item = (&str, Style)> {
        let start = line.checked_sub(1).map_or(0, |line| self.lines[line]);
        self.spans[start..self.lines[line]]
            .iter()
            .map(|(range, style)| (&self.text[range.clone()], *style))
    }

    fn write(&mut self, text: impl Display) -> Range<usize> {
        let start = self.text.len();
        let _ = write!(self.text, "{text}");
        start..self.text.len()
    }
}

/// Where `part`, a slice of `text`, is in it.
fn range_in(text: &str, part: &str) -> Range<usize> {
    let start = part.as_ptr() as usize - text.as_ptr() as usize;
    start..start + part.len()
}

/// Word-wrap one logical line to `width` columns, preserving its leading
/// indentation and hard-splitting words longer than the available width
/// (e.g. long unbroken paths). `line` gets the indentation and the text of
/// each resulting line, both slices of `text`.
pub(super) fn wrap_text<'a>(text: &'a str, width: usize, mut line: impl FnMut(&'a str, &'a str)) {
    if width == 0 || text.width() <= width {
        return line(&text[..0], text);
    }
    let body = text.trim_start_matches(' ');
    if body.is_empty() {
        return line(body, body);
    }
    let indent = &text[..text.len() - body.len()];
    let avail = width.saturating_sub(indent.width()).max(1);

    // French puts a space before `:` and `?` that must not end a line there.
    let breaks = |c: char| c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{202f}');
    // The line being filled is body[start..end], `used` cells wide.
    let (mut start, mut end, mut used) = (0, 0, 0);
    while end < body.len() {
        // The next word, or the next run of spaces.
        let rest = &body[end..];
        let is_space = rest.starts_with(breaks);
        let word = rest
            .find(|c: char| breaks(c) != is_space)
            .map_or(rest, |len| &rest[..len]);
        let word_width = word.width();
        if used > 0 && used + word_width > avail {
            line(indent, &body[start..end]);
            (start, used) = (end, 0);
        }
        if used + word_width <= avail {
            end += word.len();
            used += word_width;
            continue;
        }
        for cluster in word.graphemes(true) {
            let cluster_width = cluster.width();
            if used > 0 && used + cluster_width > avail {
                line(indent, &body[start..end]);
                (start, used) = (end, 0);
            }
            end += cluster.len();
            used += cluster_width;
        }
    }
    line(indent, &body[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap_text(text: &str, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        super::wrap_text(text, width, |indent, part| {
            lines.push(format!("{indent}{part}"));
        });
        lines
    }

    #[test]
    fn wrap_text_short_line_unchanged() {
        assert_eq!(wrap_text("hello world", 20), vec!["hello world"]);
        assert_eq!(wrap_text("", 10), vec![""]);
        // Internal alignment spacing survives when no wrapping is needed
        assert_eq!(
            wrap_text("PID             123", 40),
            vec!["PID             123"]
        );
    }

    #[test]
    fn wrap_text_exact_width() {
        assert_eq!(wrap_text("abcde", 5), vec!["abcde"]);
    }

    #[test]
    fn wrap_text_wraps_at_word_boundaries() {
        assert_eq!(wrap_text("foo bar baz", 7), vec!["foo bar", " baz"]);
        assert_eq!(
            wrap_text("a foo\u{a0}: b", 6),
            vec!["a ", "foo\u{a0}: ", "b"]
        );
    }

    #[test]
    fn wrap_text_hard_splits_long_words() {
        assert_eq!(
            wrap_text("C:\\averyveryverylongpath", 10),
            vec!["C:\\averyve", "ryverylong", "path"]
        );
    }

    #[test]
    fn wrap_text_preserves_indent() {
        assert_eq!(
            wrap_text("   foo bar baz", 7),
            vec!["   foo ", "   bar ", "   baz"]
        );
        assert_eq!(wrap_text("     ", 3), vec![""]);
    }

    #[test]
    fn wrap_text_zero_width_is_passthrough() {
        assert_eq!(wrap_text("abc", 0), vec!["abc"]);
    }

    #[test]
    fn wrap_text_wide_chars() {
        // Each ideograph is two columns wide, so only two fit in four columns
        assert_eq!(wrap_text("日日日", 4), vec!["日日", "日"]);
        assert_eq!(wrap_text("👍🏽AB", 2), ["👍🏽", "AB"]);
    }

    #[test]
    fn lines_are_measured_and_wrapped_in_place() {
        let style = Style::default();
        let mut lines = TextLines::take();
        lines.push(style, "内存");
        lines.push(style, 42);
        lines.end();
        lines.wrapped(style, format_args!("foo {}\n\n  end", "bar"), 4);
        lines.wrapped_line(style, "> ", "", 4);
        let shown: Vec<String> = (0..lines.len())
            .map(|line| lines.spans(line).map(|(text, _)| text).collect())
            .collect();
        assert_eq!(shown, ["内存42", "foo ", "bar", "", "  en", "  d", "> "]);
        assert_eq!((lines.width(0..lines.len()), lines.width(2..4)), (6, 3));
        assert_eq!(lines.width(0..0), 0);

        let buffer = lines.text.as_ptr();
        lines.recycle();
        let lines = TextLines::take();
        assert_eq!((lines.len(), lines.text.as_ptr()), (0, buffer));
    }
}
