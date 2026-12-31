#![forbid(unsafe_code)]

#[derive(Default)]
pub(crate) struct Ignore {
    names: Vec<Glob>,
    paths: Vec<Glob>,
}

impl Ignore {
    pub(crate) fn new(patterns: &[String]) -> Ignore {
        let mut ignore = Ignore::default();
        for pattern in patterns {
            let mut trimmed = pattern.as_str();
            loop {
                if let Some(rest) = trimmed.strip_prefix("./") {
                    trimmed = rest;
                } else if let Some(rest) = trimmed.strip_prefix('/') {
                    trimmed = rest;
                } else {
                    break;
                }
            }
            let trimmed = trimmed.trim_end_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.contains('/') {
                ignore.paths.push(Glob::compile(trimmed, true));
            } else {
                ignore.names.push(Glob::compile(trimmed, false));
            }
        }
        ignore
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty() && self.paths.is_empty()
    }

    #[inline]
    pub(crate) fn wants_paths(&self) -> bool {
        !self.paths.is_empty()
    }

    #[inline]
    pub(crate) fn skips_name_bytes(&self, name: &[u8]) -> bool {
        self.names.iter().any(|glob| glob.matches_bytes(name))
    }

    #[inline]
    pub(crate) fn skips_path_bytes(&self, path: &[u8]) -> bool {
        self.paths.iter().any(|glob| glob.matches_bytes(path))
    }
}

#[cfg(test)]
pub(crate) fn matches(pattern: &str, text: &str) -> bool {
    Glob::compile(pattern, pattern.contains('/')).matches_bytes(text.as_bytes())
}

#[derive(Clone, Debug)]
enum Glob {
    Exact(Box<[u8]>),
    Prefix {
        prefix: Box<[u8]>,
        allow_slash: bool,
    },
    Suffix {
        suffix: Box<[u8]>,
        allow_slash: bool,
    },
    AnyNoSlash,
    AnyAll,
    Nfa(Box<[State]>),
}

#[derive(Clone, Debug)]
enum State {
    Literal(char),
    AnyChar,
    Star,
    GlobStar,
    GlobStarDirEntry,
    GlobStarDirConsume,
    Class {
        negated: bool,
        ranges: Box<[(char, char)]>,
    },
}

impl Glob {
    fn compile(pattern: &str, is_path: bool) -> Glob {
        let states = parse_states(pattern);

        if states.is_empty() {
            return Glob::Exact(Box::new([]));
        }

        if states.len() == 1 {
            match &states[0] {
                State::Star => return Glob::AnyNoSlash,
                State::GlobStar => return Glob::AnyAll,
                _ => {}
            }
        }

        if states
            .iter()
            .all(|state| matches!(state, State::Literal(_)))
        {
            let mut literal = String::with_capacity(pattern.len());
            for state in &states {
                if let State::Literal(c) = *state {
                    literal.push(c);
                }
            }
            return Glob::Exact(literal.into_bytes().into_boxed_slice());
        }

        if let Some((last, head)) = states.split_last()
            && matches!(last, State::Star | State::GlobStar)
            && head.iter().all(|state| matches!(state, State::Literal(_)))
        {
            let mut literal = String::with_capacity(pattern.len());
            for state in head {
                if let State::Literal(c) = *state {
                    literal.push(c);
                }
            }
            return Glob::Prefix {
                prefix: literal.into_bytes().into_boxed_slice(),
                allow_slash: matches!(last, State::GlobStar) || !is_path,
            };
        }

        if let Some((first, tail)) = states.split_first()
            && matches!(first, State::Star | State::GlobStar)
            && tail.iter().all(|state| matches!(state, State::Literal(_)))
        {
            let mut literal = String::with_capacity(pattern.len());
            for state in tail {
                if let State::Literal(c) = *state {
                    literal.push(c);
                }
            }
            return Glob::Suffix {
                suffix: literal.into_bytes().into_boxed_slice(),
                allow_slash: matches!(first, State::GlobStar) || !is_path,
            };
        }

        Glob::Nfa(states.into_boxed_slice())
    }

    #[inline]
    fn matches_bytes(&self, text: &[u8]) -> bool {
        match self {
            Glob::Exact(lit) => text == lit.as_ref(),
            Glob::Prefix {
                prefix,
                allow_slash,
            } => {
                text.starts_with(prefix)
                    && (*allow_slash || memchr::memchr(b'/', &text[prefix.len()..]).is_none())
            }
            Glob::Suffix {
                suffix,
                allow_slash,
            } => {
                text.ends_with(suffix)
                    && (*allow_slash
                        || memchr::memchr(b'/', &text[..text.len() - suffix.len()]).is_none())
            }
            Glob::AnyNoSlash => memchr::memchr(b'/', text).is_none(),
            Glob::AnyAll => true,
            Glob::Nfa(states) => {
                if states.len() < 128 {
                    match_nfa_u128(states, text)
                } else {
                    match_nfa_vec(states, text)
                }
            }
        }
    }
}

fn parse_states(pattern: &str) -> Vec<State> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut states = Vec::with_capacity(chars.len());
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '\\' => {
                index += 1;
                if index < chars.len() {
                    states.push(State::Literal(chars[index]));
                    index += 1;
                } else {
                    states.push(State::Literal('\\'));
                }
            }
            '?' => {
                states.push(State::AnyChar);
                index += 1;
            }
            '*' => {
                let start = index;
                while index < chars.len() && chars[index] == '*' {
                    index += 1;
                }
                let run = index - start;
                if run >= 2 {
                    let at_segment_start = start == 0 || chars[start - 1] == '/';
                    if at_segment_start && index < chars.len() && chars[index] == '/' {
                        index += 1;
                        while index < chars.len() && chars[index] == '/' {
                            index += 1;
                        }
                        if !matches!(states.last(), Some(State::GlobStarDirConsume)) {
                            states.push(State::GlobStarDirEntry);
                            states.push(State::GlobStarDirConsume);
                        }
                    } else if !matches!(states.last(), Some(State::GlobStar)) {
                        states.push(State::GlobStar);
                    }
                } else if !matches!(states.last(), Some(State::Star | State::GlobStar)) {
                    states.push(State::Star);
                }
            }
            '[' => {
                if let Some((class, next_index)) = parse_class(&chars, index) {
                    states.push(class);
                    index = next_index;
                } else {
                    states.push(State::Literal('['));
                    index += 1;
                }
            }
            ch => {
                states.push(State::Literal(ch));
                index += 1;
            }
        }
    }

    states
}

fn parse_class(chars: &[char], open: usize) -> Option<(State, usize)> {
    let mut index = open + 1;
    if index >= chars.len() {
        return None;
    }
    let negated = if matches!(chars[index], '!' | '^') {
        index += 1;
        true
    } else {
        false
    };
    let mut ranges: Vec<(char, char)> = Vec::new();
    let mut first = true;
    while index < chars.len() {
        if chars[index] == ']' && !first {
            return Some((
                State::Class {
                    negated,
                    ranges: ranges.into_boxed_slice(),
                },
                index + 1,
            ));
        }
        first = false;
        let start = if chars[index] == '\\' && index + 1 < chars.len() {
            index += 1;
            let ch = chars[index];
            index += 1;
            ch
        } else {
            let ch = chars[index];
            index += 1;
            ch
        };
        if index + 1 < chars.len() && chars[index] == '-' && chars[index + 1] != ']' {
            index += 1;
            let end = if chars[index] == '\\' && index + 1 < chars.len() {
                index += 1;
                let ch = chars[index];
                index += 1;
                ch
            } else {
                let ch = chars[index];
                index += 1;
                ch
            };
            let (lo, hi) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            ranges.push((lo, hi));
        } else {
            ranges.push((start, start));
        }
    }
    None
}

#[derive(Clone, Copy)]
enum Unit {
    Char(char),
    InvalidByte,
}

#[inline]
fn next_unit(bytes: &[u8]) -> (Unit, usize) {
    let b0 = bytes[0];
    if b0 < 0x80 {
        return (Unit::Char(b0 as char), 1);
    }
    let expected = if b0 & 0b1110_0000 == 0b1100_0000 {
        2
    } else if b0 & 0b1111_0000 == 0b1110_0000 {
        3
    } else if b0 & 0b1111_1000 == 0b1111_0000 {
        4
    } else {
        return (Unit::InvalidByte, 1);
    };
    if bytes.len() >= expected
        && let Ok(text) = std::str::from_utf8(&bytes[..expected])
        && let Some(ch) = text.chars().next()
    {
        return (Unit::Char(ch), expected);
    }
    (Unit::InvalidByte, 1)
}

#[inline]
fn epsilon_closure_u128(states: &[State], mut mask: u128) -> u128 {
    let mut index = 0;
    while index < states.len() {
        if (mask >> index) & 1 != 0 {
            match states[index] {
                State::Star | State::GlobStar => {
                    mask |= 1u128 << (index + 1);
                }
                State::GlobStarDirEntry => {
                    mask |= 1u128 << (index + 1);
                    mask |= 1u128 << (index + 2);
                }
                _ => {}
            }
        }
        index += 1;
    }
    mask
}

fn match_nfa_u128(states: &[State], text: &[u8]) -> bool {
    let accept = 1u128 << states.len();
    let mut active = epsilon_closure_u128(states, 1u128);
    let mut pos = 0;
    while pos < text.len() {
        if active == 0 {
            return false;
        }
        let (unit, width) = next_unit(&text[pos..]);
        pos += width;
        let is_slash = matches!(unit, Unit::Char('/'));
        let mut next = 0u128;
        let mut bits = active & !accept;
        while bits != 0 {
            let index = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            match &states[index] {
                State::Literal(expected) => {
                    if matches!(unit, Unit::Char(ch) if ch == *expected) {
                        next |= 1u128 << (index + 1);
                    }
                }
                State::AnyChar => {
                    if !is_slash {
                        next |= 1u128 << (index + 1);
                    }
                }
                State::Star => {
                    if !is_slash {
                        next |= 1u128 << index;
                    }
                }
                State::GlobStar => {
                    next |= 1u128 << index;
                }
                State::GlobStarDirEntry => {}
                State::GlobStarDirConsume => {
                    next |= 1u128 << index;
                    if is_slash {
                        next |= 1u128 << (index + 1);
                    }
                }
                State::Class { negated, ranges } => {
                    if !is_slash && let Unit::Char(ch) = unit {
                        let matched = ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
                        if matched ^ *negated {
                            next |= 1u128 << (index + 1);
                        }
                    }
                }
            }
        }
        active = epsilon_closure_u128(states, next);
    }
    (active & accept) != 0
}

fn epsilon_closure_vec(states: &[State], active: &mut [bool]) {
    for index in 0..states.len() {
        if !active[index] {
            continue;
        }
        match states[index] {
            State::Star | State::GlobStar => {
                active[index + 1] = true;
            }
            State::GlobStarDirEntry => {
                active[index + 1] = true;
                active[index + 2] = true;
            }
            _ => {}
        }
    }
}

fn match_nfa_vec(states: &[State], text: &[u8]) -> bool {
    let n = states.len();
    let mut active = vec![false; n + 1];
    let mut next = vec![false; n + 1];
    active[0] = true;
    epsilon_closure_vec(states, &mut active);

    let mut pos = 0;
    while pos < text.len() {
        let (unit, width) = next_unit(&text[pos..]);
        pos += width;
        let is_slash = matches!(unit, Unit::Char('/'));
        next.fill(false);
        let mut any = false;
        for index in 0..n {
            if !active[index] {
                continue;
            }
            match &states[index] {
                State::Literal(expected) => {
                    if matches!(unit, Unit::Char(ch) if ch == *expected) {
                        next[index + 1] = true;
                        any = true;
                    }
                }
                State::AnyChar => {
                    if !is_slash {
                        next[index + 1] = true;
                        any = true;
                    }
                }
                State::Star => {
                    if !is_slash {
                        next[index] = true;
                        any = true;
                    }
                }
                State::GlobStar => {
                    next[index] = true;
                    any = true;
                }
                State::GlobStarDirEntry => {}
                State::GlobStarDirConsume => {
                    next[index] = true;
                    any = true;
                    if is_slash {
                        next[index + 1] = true;
                    }
                }
                State::Class { negated, ranges } => {
                    if !is_slash && let Unit::Char(ch) = unit {
                        let matched = ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
                        if matched ^ *negated {
                            next[index + 1] = true;
                            any = true;
                        }
                    }
                }
            }
        }
        if !any {
            return false;
        }
        epsilon_closure_vec(states, &mut next);
        std::mem::swap(&mut active, &mut next);
    }
    active[n]
}
