//! Lightweight, linear-time regular expression matcher for process filtering.
//!
//! Supports standard regex syntax (`|`, `()`, `(?:...)`, `(?i)`, `.`, `*`, `+`,
//! `?`, `{n,m}`, `^`, `$`, `[...]`, `[^...]`, `\d`, `\w`, `\s`, etc.) with
//! case-insensitive unanchored matching and a Thompson NFA engine (O(n * m)
//! worst-case time, immune to catastrophic backtracking, zero heap allocation
//! on the common <= 128-state path).
//!
//! Plain patterns without regex metacharacters take a direct substring fast
//! path. Invalid regex syntax (e.g., while typing interactively in F4 Filter)
//! gracefully falls back to case-insensitive literal substring matching.

use crate::system::ProcessInfo;

const MAX_NFA_STATES: usize = 4096;
const MAX_REPEAT_COUNT: usize = 256;
const MAX_NESTING_DEPTH: usize = 64;
const UNPATCHED: usize = usize::MAX;

/// Compiled process filter pattern.
#[derive(Debug, Clone, Default)]
pub struct FilterPattern {
    raw: String,
    lower: String,
    matcher: FilterMatcher,
    as_pid: Option<u32>,
}

#[derive(Debug, Clone, Default)]
enum FilterMatcher {
    #[default]
    Empty,
    Literal,
    Regex(Nfa),
    LiteralFallback,
}

impl FilterPattern {
    /// Compile a filter string. Never fails: invalid regex syntax falls back
    /// to case-insensitive literal substring matching.
    pub fn new(raw: impl Into<String>) -> Self {
        let raw = raw.into();
        if raw.is_empty() {
            return Self::default();
        }
        let lower = raw.to_lowercase();
        let as_pid = lower.parse::<u32>().ok();

        let matcher = if !contains_regex_meta(&raw) {
            FilterMatcher::Literal
        } else {
            match Nfa::compile(&raw) {
                Ok(nfa) => FilterMatcher::Regex(nfa),
                Err(()) => FilterMatcher::LiteralFallback,
            }
        };

        Self {
            raw,
            lower,
            matcher,
            as_pid,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    pub fn as_lower(&self) -> &str {
        &self.lower
    }

    pub fn clear(&mut self) {
        self.raw.clear();
        self.lower.clear();
        self.matcher = FilterMatcher::Empty;
        self.as_pid = None;
    }

    /// Match against a pre-lowercased string.
    pub fn is_match_lower(&self, haystack_lower: &str) -> bool {
        match &self.matcher {
            FilterMatcher::Empty => true,
            FilterMatcher::Literal | FilterMatcher::LiteralFallback => {
                haystack_lower.contains(&self.lower)
            }
            FilterMatcher::Regex(nfa) => nfa.is_match(haystack_lower),
        }
    }

    /// Match against a process's name, command line, user, or PID.
    pub fn matches_process(&self, p: &ProcessInfo) -> bool {
        match &self.matcher {
            FilterMatcher::Empty => true,
            FilterMatcher::Literal | FilterMatcher::LiteralFallback => {
                p.name_lower.contains(&self.lower)
                    || p.command_lower.contains(&self.lower)
                    || self.as_pid.is_some_and(|n| p.pid == n)
                    || p.user_lower.contains(&self.lower)
            }
            FilterMatcher::Regex(nfa) => {
                if nfa.is_match(&p.name_lower)
                    || nfa.is_match(&p.command_lower)
                    || nfa.is_match(&p.user_lower)
                {
                    return true;
                }
                let mut buf = [0u8; 10];
                let pid_str = format_u32_stack(p.pid, &mut buf);
                nfa.is_match(pid_str)
            }
        }
    }
}

fn contains_regex_meta(s: &str) -> bool {
    s.bytes().any(|b| {
        matches!(
            b,
            b'|' | b'.'
                | b'*'
                | b'+'
                | b'?'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'^'
                | b'$'
                | b'\\'
        )
    })
}

fn format_u32_stack(mut n: u32, buf: &mut [u8; 10]) -> &str {
    if n == 0 {
        buf[9] = b'0';
        return std::str::from_utf8(&buf[9..]).unwrap_or("0");
    }
    let mut i = 10;
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}

// ============================================================================
// AST & Recursive-Descent Parser
// ============================================================================

#[derive(Debug, Clone)]
enum Expr {
    Empty,
    AnchorStart,
    AnchorEnd,
    Atom(CharMatcher),
    Concat(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        inner: Box<Expr>,
        min: usize,
        max: Option<usize>,
    },
}

#[derive(Debug, Clone)]
enum CharMatcher {
    Any,
    Literal(char), // lowercased
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
}

#[derive(Debug, Clone)]
enum ClassItem {
    Char(char),        // lowercased
    Range(char, char), // raw bounds; matched case-insensitively
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

impl CharMatcher {
    #[inline]
    fn matches(&self, ch: char) -> bool {
        match self {
            CharMatcher::Any => true,
            CharMatcher::Literal(c) => ch == *c,
            CharMatcher::Digit => ch.is_ascii_digit(),
            CharMatcher::NonDigit => !ch.is_ascii_digit(),
            CharMatcher::Word => ch.is_alphanumeric() || ch == '_',
            CharMatcher::NonWord => !(ch.is_alphanumeric() || ch == '_'),
            CharMatcher::Space => ch.is_whitespace(),
            CharMatcher::NonSpace => !ch.is_whitespace(),
            CharMatcher::Class { negated, items } => {
                let hit = items.iter().any(|item| item.matches(ch));
                if *negated { !hit } else { hit }
            }
        }
    }
}

impl ClassItem {
    #[inline]
    fn matches(&self, ch: char) -> bool {
        match self {
            ClassItem::Char(c) => ch == *c,
            ClassItem::Range(lo, hi) => {
                if ch >= *lo && ch <= *hi {
                    return true;
                }
                if ch.is_ascii_lowercase() {
                    let up = ch.to_ascii_uppercase();
                    if up >= *lo && up <= *hi {
                        return true;
                    }
                } else if !ch.is_ascii() {
                    for up in ch.to_uppercase() {
                        if up >= *lo && up <= *hi {
                            return true;
                        }
                    }
                }
                false
            }
            ClassItem::Digit => ch.is_ascii_digit(),
            ClassItem::NonDigit => !ch.is_ascii_digit(),
            ClassItem::Word => ch.is_alphanumeric() || ch == '_',
            ClassItem::NonWord => !(ch.is_alphanumeric() || ch == '_'),
            ClassItem::Space => ch.is_whitespace(),
            ClassItem::NonSpace => !ch.is_whitespace(),
        }
    }
}

#[inline]
fn lower_char(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(chars: &'a [char]) -> Self {
        Self {
            chars,
            pos: 0,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn parse(mut self) -> Result<Expr, ()> {
        let expr = self.parse_alt()?;
        if self.pos != self.chars.len() {
            return Err(());
        }
        Ok(expr)
    }

    fn parse_alt(&mut self) -> Result<Expr, ()> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Expr, ()> {
        let mut parts = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            parts.push(self.parse_quantified()?);
        }
        match parts.len() {
            0 => Ok(Expr::Empty),
            1 => Ok(parts.pop().unwrap()),
            _ => Ok(Expr::Concat(parts)),
        }
    }

    fn parse_quantified(&mut self) -> Result<Expr, ()> {
        let mut expr = self.parse_atom()?;
        let bounds = match self.peek() {
            Some('*') => {
                self.pos += 1;
                Some((0, None))
            }
            Some('+') => {
                self.pos += 1;
                Some((1, None))
            }
            Some('?') => {
                self.pos += 1;
                Some((0, Some(1)))
            }
            Some('{') => self.try_parse_braced_quantifier()?,
            _ => None,
        };
        if let Some((min, max)) = bounds {
            // Consume optional lazy modifier `?` (identical for boolean is_match).
            if self.peek() == Some('?') {
                self.pos += 1;
            }
            // Reject ungrouped stacked quantifiers (e.g. `c++`, `g++`, `notepad++`, `a+*`)
            // so FilterPattern cleanly falls back to literal substring matching.
            match self.peek() {
                Some('*' | '+' | '?') => return Err(()),
                Some('{') => {
                    let saved = self.pos;
                    if self.try_parse_braced_quantifier()?.is_some() {
                        return Err(());
                    }
                    self.pos = saved;
                }
                _ => {}
            }
            // Anchors cannot be quantified meaningfully; treat as syntax error.
            if matches!(expr, Expr::AnchorStart | Expr::AnchorEnd) {
                return Err(());
            }
            expr = Expr::Repeat {
                inner: Box::new(expr),
                min,
                max,
            };
        }
        Ok(expr)
    }

    /// Parses `{n}`, `{n,}`, `{n,m}` if valid. Returns `Ok(None)` if `{` does
    /// not begin a numeric quantifier (e.g. a Windows GUID `{8a69d345-...}`),
    /// leaving `self.pos` unchanged so `{` is parsed as a literal.
    fn try_parse_braced_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, ()> {
        let saved = self.pos;
        if self.next() != Some('{') {
            return Ok(None);
        }
        let Some(min) = self.parse_digits() else {
            self.pos = saved;
            return Ok(None);
        };
        match self.peek() {
            Some('}') => {
                self.pos += 1;
                if min > MAX_REPEAT_COUNT {
                    return Err(());
                }
                Ok(Some((min, Some(min))))
            }
            Some(',') => {
                self.pos += 1;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    if min > MAX_REPEAT_COUNT {
                        return Err(());
                    }
                    Ok(Some((min, None)))
                } else if let Some(max) = self.parse_digits() {
                    if self.peek() == Some('}') {
                        self.pos += 1;
                        if min > max || max > MAX_REPEAT_COUNT {
                            return Err(());
                        }
                        Ok(Some((min, Some(max))))
                    } else {
                        self.pos = saved;
                        Ok(None)
                    }
                } else {
                    self.pos = saved;
                    Ok(None)
                }
            }
            _ => {
                self.pos = saved;
                Ok(None)
            }
        }
    }

    fn parse_digits(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut val: usize = 0;
        while let Some(c) = self.peek() {
            if let Some(d) = c.to_digit(10) {
                self.pos += 1;
                val = val.saturating_mul(10).saturating_add(d as usize);
            } else {
                break;
            }
        }
        if self.pos == start { None } else { Some(val) }
    }

    fn parse_atom(&mut self) -> Result<Expr, ()> {
        let c = self.next().ok_or(())?;
        match c {
            '^' => Ok(Expr::AnchorStart),
            '$' => Ok(Expr::AnchorEnd),
            '.' => Ok(Expr::Atom(CharMatcher::Any)),
            '*' | '+' | '?' | ')' => Err(()),
            '(' => self.parse_group(),
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            other => {
                if other.is_ascii() {
                    Ok(Expr::Atom(CharMatcher::Literal(other.to_ascii_lowercase())))
                } else {
                    let mut lowered: Vec<Expr> = other
                        .to_lowercase()
                        .map(|lc| Expr::Atom(CharMatcher::Literal(lc)))
                        .collect();
                    match lowered.len() {
                        0 => Ok(Expr::Atom(CharMatcher::Literal(other))),
                        1 => Ok(lowered.pop().unwrap()),
                        _ => Ok(Expr::Concat(lowered)),
                    }
                }
            }
        }
    }

    fn parse_group(&mut self) -> Result<Expr, ()> {
        if self.depth >= MAX_NESTING_DEPTH {
            return Err(());
        }
        self.depth += 1;
        // Support `(?:...)`, `(?i:...)`, and inline `(?i)`.
        if self.peek() == Some('?') {
            self.pos += 1;
            match self.peek() {
                Some(':') => {
                    self.pos += 1;
                }
                Some('i') => {
                    self.pos += 1;
                    match self.peek() {
                        Some(':') => {
                            self.pos += 1;
                        }
                        Some(')') => {
                            self.pos += 1;
                            self.depth -= 1;
                            return Ok(Expr::Empty);
                        }
                        _ => return Err(()),
                    }
                }
                _ => return Err(()),
            }
        }
        let inner = self.parse_alt()?;
        if self.next() != Some(')') {
            return Err(());
        }
        self.depth -= 1;
        Ok(inner)
    }

    fn parse_escape(&mut self) -> Result<Expr, ()> {
        let c = self.next().ok_or(())?;
        let matcher = match c {
            'd' => CharMatcher::Digit,
            'D' => CharMatcher::NonDigit,
            'w' => CharMatcher::Word,
            'W' => CharMatcher::NonWord,
            's' => CharMatcher::Space,
            'S' => CharMatcher::NonSpace,
            't' => CharMatcher::Literal('\t'),
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            other => CharMatcher::Literal(lower_char(other)),
        };
        Ok(Expr::Atom(matcher))
    }

    fn parse_class(&mut self) -> Result<Expr, ()> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = self.next().ok_or(())?;
            if c == ']' && !first {
                break;
            }
            first = false;

            let item = if c == '\\' {
                let esc = self.next().ok_or(())?;
                match esc {
                    'd' => {
                        items.push(ClassItem::Digit);
                        continue;
                    }
                    'D' => {
                        items.push(ClassItem::NonDigit);
                        continue;
                    }
                    'w' => {
                        items.push(ClassItem::Word);
                        continue;
                    }
                    'W' => {
                        items.push(ClassItem::NonWord);
                        continue;
                    }
                    's' => {
                        items.push(ClassItem::Space);
                        continue;
                    }
                    'S' => {
                        items.push(ClassItem::NonSpace);
                        continue;
                    }
                    't' => '\t',
                    'n' => '\n',
                    'r' => '\r',
                    other => other,
                }
            } else {
                c
            };

            // Check for range `a-z` (only when `-` is followed by a non-`]` char).
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&n| n != ']') {
                self.pos += 1; // consume '-'
                let end_raw = match self.next().ok_or(())? {
                    '\\' => match self.next().ok_or(())? {
                        't' => '\t',
                        'n' => '\n',
                        'r' => '\r',
                        'd' | 'D' | 'w' | 'W' | 's' | 'S' => return Err(()),
                        other => other,
                    },
                    other => other,
                };
                if item > end_raw {
                    return Err(());
                }
                items.push(ClassItem::Range(item, end_raw));
            } else {
                items.push(ClassItem::Char(lower_char(item)));
            }
        }
        Ok(Expr::Atom(CharMatcher::Class { negated, items }))
    }
}

// ============================================================================
// Thompson NFA Compiler & Linear-Time Simulator
// ============================================================================

#[derive(Debug, Clone)]
enum State {
    Match,
    Jump(usize),
    Char { matcher: CharMatcher, out: usize },
    Split(usize, usize),
    AnchorStart(usize),
    AnchorEnd(usize),
}

#[derive(Debug, Clone, Copy)]
enum Patch {
    Out(usize),
    Split2(usize),
}

struct Frag {
    start: usize,
    exits: Vec<Patch>,
}

#[derive(Debug, Clone)]
struct Nfa {
    states: Vec<State>,
    start: usize,
    match_state: usize,
}

impl Nfa {
    fn compile(pattern: &str) -> Result<Self, ()> {
        let chars: Vec<char> = pattern.chars().collect();
        let expr = Parser::new(&chars).parse()?;

        let mut compiler = Compiler { states: Vec::new() };
        let frag = compiler.emit(&expr)?;
        let match_state = compiler.push(State::Match)?;
        compiler.patch(&frag.exits, match_state);

        Ok(Self {
            states: compiler.states,
            start: frag.start,
            match_state,
        })
    }

    fn is_match(&self, haystack_lower: &str) -> bool {
        if self.states.len() <= 128 {
            self.is_match_small(haystack_lower)
        } else {
            self.is_match_large(haystack_lower)
        }
    }

    /// Zero-allocation stack-bitset path for NFAs with <= 128 states.
    fn is_match_small(&self, haystack_lower: &str) -> bool {
        let mut cur = [0u64; 2];
        let mut stack = [0usize; 128];

        self.add_state_small(
            self.start,
            true,
            haystack_lower.is_empty(),
            &mut cur,
            &mut stack,
        );
        if bit_get(&cur, self.match_state) {
            return true;
        }

        let len = haystack_lower.len();
        for (idx, ch) in haystack_lower.char_indices() {
            let at_end = idx + ch.len_utf8() == len;
            let mut next = [0u64; 2];

            // Step every active state in `cur`.
            for (word_idx, &word) in cur.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let s = word_idx * 64 + tz;
                    if let State::Char { matcher, out } = &self.states[s]
                        && matcher.matches(ch)
                    {
                        self.add_state_small(*out, false, at_end, &mut next, &mut stack);
                    }
                }
            }

            // Unanchored search: allow a fresh match starting after `ch`.
            self.add_state_small(self.start, false, at_end, &mut next, &mut stack);
            cur = next;
            if bit_get(&cur, self.match_state) {
                return true;
            }
        }
        false
    }

    fn add_state_small(
        &self,
        start: usize,
        at_start: bool,
        at_end: bool,
        set: &mut [u64; 2],
        stack: &mut [usize; 128],
    ) {
        let mut sp = 0;
        if !bit_set(set, start) {
            return;
        }
        stack[sp] = start;
        sp += 1;
        while sp > 0 {
            sp -= 1;
            let s = stack[sp];
            match self.states[s] {
                State::Jump(out) => {
                    if bit_set(set, out) {
                        stack[sp] = out;
                        sp += 1;
                    }
                }
                State::Split(a, b) => {
                    if bit_set(set, a) {
                        stack[sp] = a;
                        sp += 1;
                    }
                    if bit_set(set, b) {
                        stack[sp] = b;
                        sp += 1;
                    }
                }
                State::AnchorStart(out) => {
                    if at_start && bit_set(set, out) {
                        stack[sp] = out;
                        sp += 1;
                    }
                }
                State::AnchorEnd(out) => {
                    if at_end && bit_set(set, out) {
                        stack[sp] = out;
                        sp += 1;
                    }
                }
                State::Char { .. } | State::Match => {}
            }
        }
    }

    /// General path for NFAs with > 128 states.
    fn is_match_large(&self, haystack_lower: &str) -> bool {
        let words = self.states.len().div_ceil(64);
        let mut cur = vec![0u64; words];
        let mut next = vec![0u64; words];
        let mut stack = Vec::with_capacity(64);

        self.add_state_large(
            self.start,
            true,
            haystack_lower.is_empty(),
            &mut cur,
            &mut stack,
        );
        if vec_bit_get(&cur, self.match_state) {
            return true;
        }

        let len = haystack_lower.len();
        for (idx, ch) in haystack_lower.char_indices() {
            let at_end = idx + ch.len_utf8() == len;
            next.fill(0);

            for (word_idx, &word) in cur.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let tz = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let s = word_idx * 64 + tz;
                    if let State::Char { matcher, out } = &self.states[s]
                        && matcher.matches(ch)
                    {
                        self.add_state_large(*out, false, at_end, &mut next, &mut stack);
                    }
                }
            }

            self.add_state_large(self.start, false, at_end, &mut next, &mut stack);
            std::mem::swap(&mut cur, &mut next);
            if vec_bit_get(&cur, self.match_state) {
                return true;
            }
        }
        false
    }

    fn add_state_large(
        &self,
        start: usize,
        at_start: bool,
        at_end: bool,
        set: &mut [u64],
        stack: &mut Vec<usize>,
    ) {
        if !vec_bit_set(set, start) {
            return;
        }
        stack.push(start);
        while let Some(s) = stack.pop() {
            match self.states[s] {
                State::Jump(out) => {
                    if vec_bit_set(set, out) {
                        stack.push(out);
                    }
                }
                State::Split(a, b) => {
                    if vec_bit_set(set, a) {
                        stack.push(a);
                    }
                    if vec_bit_set(set, b) {
                        stack.push(b);
                    }
                }
                State::AnchorStart(out) => {
                    if at_start && vec_bit_set(set, out) {
                        stack.push(out);
                    }
                }
                State::AnchorEnd(out) => {
                    if at_end && vec_bit_set(set, out) {
                        stack.push(out);
                    }
                }
                State::Char { .. } | State::Match => {}
            }
        }
    }
}

#[inline]
fn bit_get(set: &[u64; 2], idx: usize) -> bool {
    (set[idx >> 6] & (1u64 << (idx & 63))) != 0
}

#[inline]
fn bit_set(set: &mut [u64; 2], idx: usize) -> bool {
    let mask = 1u64 << (idx & 63);
    let word = &mut set[idx >> 6];
    let was_unset = (*word & mask) == 0;
    *word |= mask;
    was_unset
}

#[inline]
fn vec_bit_get(set: &[u64], idx: usize) -> bool {
    (set[idx >> 6] & (1u64 << (idx & 63))) != 0
}

#[inline]
fn vec_bit_set(set: &mut [u64], idx: usize) -> bool {
    let mask = 1u64 << (idx & 63);
    let word = &mut set[idx >> 6];
    let was_unset = (*word & mask) == 0;
    *word |= mask;
    was_unset
}

struct Compiler {
    states: Vec<State>,
}

impl Compiler {
    fn push(&mut self, state: State) -> Result<usize, ()> {
        if self.states.len() >= MAX_NFA_STATES {
            return Err(());
        }
        let idx = self.states.len();
        self.states.push(state);
        Ok(idx)
    }

    fn patch(&mut self, exits: &[Patch], target: usize) {
        for &patch in exits {
            match patch {
                Patch::Out(idx) => match &mut self.states[idx] {
                    State::Jump(o)
                    | State::Char { out: o, .. }
                    | State::AnchorStart(o)
                    | State::AnchorEnd(o) => *o = target,
                    State::Split(_, _) | State::Match => {}
                },
                Patch::Split2(idx) => {
                    if let State::Split(_, b) = &mut self.states[idx] {
                        *b = target;
                    }
                }
            }
        }
    }

    fn emit(&mut self, expr: &Expr) -> Result<Frag, ()> {
        match expr {
            Expr::Empty => {
                let s = self.push(State::Jump(UNPATCHED))?;
                Ok(Frag {
                    start: s,
                    exits: vec![Patch::Out(s)],
                })
            }
            Expr::AnchorStart => {
                let s = self.push(State::AnchorStart(UNPATCHED))?;
                Ok(Frag {
                    start: s,
                    exits: vec![Patch::Out(s)],
                })
            }
            Expr::AnchorEnd => {
                let s = self.push(State::AnchorEnd(UNPATCHED))?;
                Ok(Frag {
                    start: s,
                    exits: vec![Patch::Out(s)],
                })
            }
            Expr::Atom(matcher) => {
                let s = self.push(State::Char {
                    matcher: matcher.clone(),
                    out: UNPATCHED,
                })?;
                Ok(Frag {
                    start: s,
                    exits: vec![Patch::Out(s)],
                })
            }
            Expr::Concat(parts) => {
                let mut iter = parts.iter();
                let Some(first) = iter.next() else {
                    return self.emit(&Expr::Empty);
                };
                let mut acc = self.emit(first)?;
                for part in iter {
                    let next = self.emit(part)?;
                    self.patch(&acc.exits, next.start);
                    acc.exits = next.exits;
                }
                Ok(acc)
            }
            Expr::Alt(branches) => {
                let mut iter = branches.iter();
                let Some(first) = iter.next() else {
                    return self.emit(&Expr::Empty);
                };
                let mut acc = self.emit(first)?;
                for branch in iter {
                    let right = self.emit(branch)?;
                    let split = self.push(State::Split(acc.start, right.start))?;
                    acc.exits.extend(right.exits);
                    acc.start = split;
                }
                Ok(acc)
            }
            Expr::Repeat { inner, min, max } => self.emit_repeat(inner, *min, *max),
        }
    }

    fn emit_repeat(&mut self, inner: &Expr, min: usize, max: Option<usize>) -> Result<Frag, ()> {
        match (min, max) {
            (0, Some(0)) => self.emit(&Expr::Empty),
            (0, Some(1)) => {
                let body = self.emit(inner)?;
                let s = self.push(State::Split(body.start, UNPATCHED))?;
                let mut exits = body.exits;
                exits.push(Patch::Split2(s));
                Ok(Frag { start: s, exits })
            }
            (0, None) => {
                let body = self.emit(inner)?;
                let s = self.push(State::Split(body.start, UNPATCHED))?;
                self.patch(&body.exits, s);
                Ok(Frag {
                    start: s,
                    exits: vec![Patch::Split2(s)],
                })
            }
            (1, None) => {
                let body = self.emit(inner)?;
                let s = self.push(State::Split(body.start, UNPATCHED))?;
                self.patch(&body.exits, s);
                Ok(Frag {
                    start: body.start,
                    exits: vec![Patch::Split2(s)],
                })
            }
            (min, Some(max)) => {
                let mut acc: Option<Frag> = None;
                for _ in 0..min {
                    let copy = self.emit(inner)?;
                    acc = Some(match acc {
                        None => copy,
                        Some(mut prev) => {
                            self.patch(&prev.exits, copy.start);
                            prev.exits = copy.exits;
                            prev
                        }
                    });
                }
                for _ in min..max {
                    let opt = self.emit_repeat(inner, 0, Some(1))?;
                    acc = Some(match acc {
                        None => opt,
                        Some(mut prev) => {
                            self.patch(&prev.exits, opt.start);
                            prev.exits = opt.exits;
                            prev
                        }
                    });
                }
                match acc {
                    Some(frag) => Ok(frag),
                    None => self.emit(&Expr::Empty),
                }
            }
            (min, None) => {
                let mut acc = self.emit(inner)?;
                for _ in 1..min {
                    let copy = self.emit(inner)?;
                    self.patch(&acc.exits, copy.start);
                    acc.exits = copy.exits;
                }
                let tail = self.emit_repeat(inner, 0, None)?;
                self.patch(&acc.exits, tail.start);
                acc.exits = tail.exits;
                Ok(acc)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        FilterPattern::new(pattern).is_match_lower(&text.to_lowercase())
    }

    #[test]
    fn literal_fast_path_matches_substrings_case_insensitively() {
        let p = FilterPattern::new("RustC");
        assert!(matches!(p.matcher, FilterMatcher::Literal));
        assert!(p.is_match_lower("rustc.exe"));
        assert!(p.is_match_lower("c:\\users\\me\\.cargo\\bin\\rustc.exe"));
        assert!(!p.is_match_lower("cargo.exe"));
    }

    #[test]
    fn alternation_matches_either_branch() {
        // Issue #151 exact repro
        assert!(matches("rustc|cargo", "rustc.exe"));
        assert!(matches("rustc|cargo", "cargo.exe"));
        assert!(matches("rustc|cargo", "C:\\.cargo\\bin\\rustc.exe"));
        assert!(!matches("rustc|cargo", "chrome.exe"));
        assert!(matches("a|b|c", "bbb"));
        assert!(!matches("a|b|c", "ddd"));
    }

    #[test]
    fn anchors_and_groups() {
        assert!(matches("^rustc", "rustc.exe"));
        assert!(!matches("^rustc", "my_rustc.exe"));
        assert!(matches(r"\.exe$", "rustc.exe"));
        assert!(!matches(r"\.exe$", "rustc.exe.bak"));
        assert!(matches("^(rustc|cargo)\\.exe$", "rustc.exe"));
        assert!(matches("^(rustc|cargo)\\.exe$", "cargo.exe"));
        assert!(!matches("^(rustc|cargo)\\.exe$", "rustdoc.exe"));
        assert!(matches("^(?:svchost|lsass)$", "svchost"));
        assert!(matches("(?i)RUSTC", "rustc.exe"));
        assert!(matches("^$", ""));
        assert!(!matches("^$", "a"));
    }

    #[test]
    fn quantifiers_and_wildcards() {
        assert!(matches("chrome.*gpu", "chrome.exe --type=gpu-process"));
        assert!(!matches("chrome.*gpu", "chrome.exe --type=renderer"));
        assert!(matches("python3?\\.exe", "python.exe"));
        assert!(matches("python3?\\.exe", "python3.exe"));
        assert!(!matches("python3?\\.exe", "python33.exe"));
        assert!(matches("a+b", "aaab"));
        assert!(!matches("a+b", "b"));
        assert!(matches("a{2,4}b", "aab"));
        assert!(matches("a{2,4}b", "aaaab"));
        assert!(!matches("a{2,4}b", "ab"));
        assert!(matches("a{3}", "aaa"));
        assert!(!matches("a{3}", "aa"));
        assert!(matches("a{2,}", "aaaaa"));
        assert!(matches("chrome.*?gpu", "chrome --type=gpu"));
    }

    #[test]
    fn character_classes_and_escapes() {
        assert!(matches("[rc]ustc", "rustc"));
        assert!(matches("[rc]ustc", "custc"));
        assert!(!matches("[rc]ustc", "dustc"));
        assert!(matches("[^0-9]+", "abc"));
        assert!(!matches("^[^0-9]+$", "123"));
        assert!(matches(r"worker-\d+", "worker-42"));
        assert!(!matches(r"worker-\d+", "worker-ab"));
        assert!(matches(r"\D+", "abc"));
        assert!(!matches(r"^\D+$", "123"));
        assert!(matches(r"[A-Z]+\.exe$", "RUSTC.EXE"));
        assert!(matches(r"[]a]", "]"));
        assert!(matches(r"[]a]", "a"));
    }

    #[test]
    fn stacked_quantifiers_fall_back_to_literal_for_cpp_names() {
        for pat in ["c++", "g++", "clang++", "notepad++", "a+*", "a+??"] {
            let fp = FilterPattern::new(pat);
            assert!(
                matches!(fp.matcher, FilterMatcher::LiteralFallback),
                "{pat} should fall back to literal"
            );
        }
        assert!(matches("notepad++", "notepad++.exe"));
        assert!(!matches("notepad++", "notepad.exe"));
        assert!(matches("c++", "c++.exe"));
        assert!(!matches("c++", "chrome.exe"));
    }

    #[test]
    fn unicode_case_folding_in_ranges_and_multichar_lowercase() {
        // [À-ß] (0xC0..=0xDF) should match lowercase 'à'..'þ'
        assert!(matches("^[À-ß]$", "à"));
        assert!(matches("^[À-ß]$", "ö"));
        // [A-Ö] (0x41..=0xD6) must not falsely match '×' (0xD7) or 'ø' (0xF8)
        assert!(!matches("^[A-Ö]$", "×"));
        assert!(!matches("^[A-Ö]$", "ø"));
        // Multi-char lowercase: 'İ' (U+0130) -> "i\u{307}"
        assert!(matches("^İ$", "İ"));
        assert!(!matches("^İ$", "i"));
    }

    #[test]
    fn invalid_regex_falls_back_to_literal_substring() {
        let p = FilterPattern::new("(rustc");
        assert!(matches!(p.matcher, FilterMatcher::LiteralFallback));
        assert!(p.is_match_lower("foo (rustc) bar"));
        assert!(!p.is_match_lower("rustc.exe"));

        // Trailing backslash
        let p2 = FilterPattern::new("c:\\");
        assert!(matches!(p2.matcher, FilterMatcher::LiteralFallback));
        assert!(p2.is_match_lower("c:\\windows\\system32"));
    }

    #[test]
    fn windows_guid_braces_match_literally() {
        assert!(matches("{8a69d345}", "app --id={8a69d345}"));
    }

    #[test]
    fn redos_pattern_runs_in_linear_time() {
        // Classic catastrophic backtracking pattern; Thompson NFA handles it in microseconds.
        assert!(!matches("^(a+)+b$", &"a".repeat(64)));
        assert!(matches("^(a+)+b$", &format!("{}b", "a".repeat(64))));
    }

    #[test]
    fn large_nfa_path_works_above_128_states() {
        let pat = "a".repeat(150);
        let fp = FilterPattern::new(format!("^{pat}$"));
        assert!(fp.is_match_lower(&pat));
        assert!(!fp.is_match_lower(&"a".repeat(149)));
    }

    #[test]
    fn matches_process_checks_name_command_user_and_pid() {
        use crate::system::ProcessArch;
        use std::sync::Arc;

        let cmd = "C:\\Users\\dev\\.cargo\\bin\\rustc.exe --crate-name app";
        let p = ProcessInfo {
            pid: 4242,
            parent_pid: 1,
            name: Arc::from("rustc.exe"),
            exe_path: Arc::from(""),
            command: Arc::from(cmd),
            user: Arc::from("SYSTEM"),
            status: b'S',
            cpu_percent: 0.0,
            mem_percent: 0.0,
            virtual_mem: 0,
            resident_mem: 0,
            shared_mem: 0,
            priority: 8,
            cpu_time: 0,
            thread_count: 1,
            start_time: 0,
            create_time_100ns: 10_000,
            handle_count: 0,
            io_read_bytes: 0,
            io_write_bytes: 0,
            io_read_rate: 0,
            io_write_rate: 0,
            gpu_percent: 0.0,
            gpu_memory: 0,
            npu_percent: 0.0,
            npu_memory: 0,
            name_lower: Arc::from("rustc.exe"),
            command_lower: Arc::from(cmd.to_lowercase()),
            user_lower: Arc::from("system"),
            efficiency_mode: false,
            is_elevated: false,
            arch: ProcessArch::Native,
            exe_updated: false,
            exe_deleted: false,
        };

        assert!(FilterPattern::new("rustc|cargo").matches_process(&p));
        assert!(FilterPattern::new("4242|9999").matches_process(&p));
        assert!(FilterPattern::new("^sys").matches_process(&p));
        assert!(FilterPattern::new("--crate-name\\s+app").matches_process(&p));
        assert!(!FilterPattern::new("^chrome|firefox$").matches_process(&p));
    }
}
