//! Frame-to-frame reuse for render buffers: a pool of cleared strings for
//! owned span text, and vectors recycled across element lifetimes. With
//! both, a steady-state frame builds its rows without heap allocations.

use crate::terminal::Span;
use std::borrow::Cow;
use std::cell::RefCell;

thread_local! {
    /// Recycled span strings (cleared, capacity kept).
    static STRING_POOL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Recycled, empty span vectors.
    static SPANS_POOL: RefCell<Vec<Vec<Span<'static>>>> = const { RefCell::new(Vec::new()) };
}

/// Pop a cleared string from the pool (or start a fresh one).
pub(super) fn pooled_string() -> String {
    STRING_POOL.with(|pool| {
        let mut s = pool
            .borrow_mut()
            .pop()
            .unwrap_or_else(|| String::with_capacity(NEW_STRING_CAP));
        s.clear();
        s
    })
}

/// Format into a pooled string.
pub(super) fn pooled_fmt(args: std::fmt::Arguments<'_>) -> String {
    let mut s = pooled_string();
    let _ = std::fmt::Write::write_fmt(&mut s, args);
    s
}

/// A pooled copy of `text`.
pub(super) fn pooled_str(text: &str) -> String {
    let mut s = pooled_string();
    s.push_str(text);
    s
}

/// Room for nearly any span, so a string pooled after a short one does not
/// have to grow when a longer one reuses it.
const NEW_STRING_CAP: usize = 64;
/// Maximum number of pooled strings retained per thread.
const MAX_POOL_LEN: usize = 256;
/// Drop unusually large strings instead of pinning their heap allocation forever.
const MAX_POOLED_STRING_CAP: usize = 512;

/// Hand a string back to the pool.
pub(super) fn recycle_string(mut text: String) {
    STRING_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < MAX_POOL_LEN && text.capacity() <= MAX_POOLED_STRING_CAP {
            text.clear();
            pool.push(text);
        }
    });
}

/// What `push` appends to a string, for use as a format argument.
pub(super) fn pooled_display(push: impl Fn(&mut String)) -> impl std::fmt::Display {
    std::fmt::from_fn(move |f| {
        let mut text = pooled_string();
        push(&mut text);
        let written = f.write_str(&text);
        recycle_string(text);
        written
    })
}

/// Hand painted spans' owned strings back to the pool and empty the vector.
pub(super) fn recycle_spans(spans: &mut Vec<Span<'_>>) {
    for span in spans.drain(..) {
        if let Cow::Owned(text) = span.content {
            recycle_string(text);
        }
    }
}

/// Pop an empty span vector from the pool (or start a fresh one).
pub(super) fn pooled_spans<'a>() -> Vec<Span<'a>> {
    recycle_vec(SPANS_POOL.with(|pool| pool.borrow_mut().pop().unwrap_or_default()))
}

/// Hand a painted span vector back, and its spans' owned strings with it.
pub(super) fn recycle_span_vec(mut spans: Vec<Span<'_>>) {
    recycle_spans(&mut spans);
    SPANS_POOL.with(|pool| pool.borrow_mut().push(recycle_vec(spans)));
}

/// Reuse an emptied vector's allocation for elements of another lifetime:
/// `collect` from `vec::IntoIter` writes in place when the element layouts
/// match, which they do for one type at two lifetimes.
pub(super) fn recycle_vec<T, U>(mut vec: Vec<T>) -> Vec<U> {
    vec.clear();
    vec.into_iter().map(|_| -> U { unreachable!() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{RowSeg, Style};

    #[test]
    fn recycled_vectors_keep_their_allocation() {
        // Row painting relies on this to reuse one segment vector per row.
        let store: Vec<RowSeg<'static>> = Vec::with_capacity(16);
        let buffer = store.as_ptr() as usize;
        let text = String::from("cell");
        let spans = [Span::raw(text.as_str())];
        let mut segs: Vec<RowSeg<'_>> = recycle_vec(store);
        assert_eq!((segs.as_ptr() as usize, segs.capacity()), (buffer, 16));
        segs.push(RowSeg {
            x: 0,
            width: 4,
            style: Style::default(),
            line_style: Style::default(),
            spans: &spans,
        });
        let store: Vec<RowSeg<'static>> = recycle_vec(segs);
        assert!(store.is_empty());
        assert_eq!((store.as_ptr() as usize, store.capacity()), (buffer, 16));
    }

    #[test]
    fn recycled_span_strings_are_reused_cleared() {
        let mut owned = pooled_fmt(format_args!("{}-{}", 12, "ab"));
        owned.reserve(64);
        let capacity = owned.capacity();
        let mut spans = vec![Span::raw(owned), Span::raw("borrowed")];
        recycle_spans(&mut spans);
        assert!(spans.is_empty());
        let reused = pooled_string();
        assert!(reused.is_empty());
        assert_eq!(reused.capacity(), capacity);
    }
}
