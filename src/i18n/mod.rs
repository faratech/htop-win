//! UI language support.
//!
//! English is compiled in ([`EN`]); every other language is a JSON pack from
//! this repository's `lang/` directory, downloaded when the user picks it.
//! The active table lives in `App::tr`; there is no global language state.

mod en;
pub mod pack;

pub use en::{EN, Strings};
pub use pack::{LANGUAGES, Language};

use std::fmt;

/// `template` with `{0}`, `{1}`, … replaced by `args`. Formats without
/// allocating, so it can go straight into a pooled string.
pub struct Fill<'a> {
    template: &'a str,
    args: &'a [&'a dyn fmt::Display],
}

/// Fill a translated template: `fill(tr.suspend_done, &[&name])`.
pub fn fill<'a>(template: &'a str, args: &'a [&'a dyn fmt::Display]) -> Fill<'a> {
    Fill { template, args }
}

impl fmt::Display for Fill<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut rest = self.template;
        while let Some(at) = rest.find('{') {
            f.write_str(&rest[..at])?;
            match placeholder(&rest[at..]).and_then(|index| self.args.get(index)) {
                Some(arg) => {
                    write!(f, "{arg}")?;
                    rest = &rest[at + 3..];
                }
                None => {
                    f.write_str("{")?;
                    rest = &rest[at + 1..];
                }
            }
        }
        f.write_str(rest)
    }
}

/// The index of a `{N}` placeholder at the start of `text`.
fn placeholder(text: &str) -> Option<usize> {
    match text.as_bytes() {
        [b'{', digit @ b'0'..=b'9', b'}', ..] => Some(usize::from(digit - b'0')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_placeholders_in_any_order() {
        assert_eq!(
            fill(EN.kill_failed, &[&"a.exe", &12, &"denied"]).to_string(),
            "Failed to terminate a.exe (12): denied"
        );
        assert_eq!(fill("{1}-{0}-{1}", &[&"a", &"b"]).to_string(), "b-a-b");
        // Values are inserted verbatim, never re-expanded.
        assert_eq!(fill("<{0}>", &[&"{0}{1}"]).to_string(), "<{0}{1}>");
        assert_eq!(fill("{0} {5} {x} {", &[&1]).to_string(), "1 {5} {x} {");
        assert_eq!(fill("进程 {0}", &[&7]).to_string(), "进程 7");
    }
}
