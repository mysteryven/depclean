//! Glob patterns like those of picomatch: braces, `**`, character classes and
//! extended globs such as `!(a|b)`.

use std::collections::HashSet;

use rayon::iter::{IntoParallelRefIterator, ParallelIterator};

/// Patterns where the ones starting with `!` exclude.
pub struct Globs {
    included: Vec<Glob>,
    excluded: Vec<Glob>,
    /// Those that are just a path, such as the directory of another workspace.
    excluded_paths: HashSet<String>,
}

impl Globs {
    /// Takes patterns relative to the root of the project.
    pub fn new<S: AsRef<str>>(patterns: impl IntoIterator<Item = S>) -> Self {
        let mut globs = Self {
            included: Vec::new(),
            excluded: Vec::new(),
            excluded_paths: HashSet::new(),
        };
        for pattern in patterns {
            // `!` at the end marks patterns for production.
            let pattern = pattern.as_ref();
            let pattern = pattern.strip_suffix('!').unwrap_or(pattern);
            match pattern.strip_prefix('!') {
                Some(pattern) if !pattern.starts_with('(') => {
                    let glob = Glob::new(pattern);
                    match glob.is_path() {
                        true => drop(globs.excluded_paths.insert(glob.base)),
                        false => globs.excluded.push(glob),
                    }
                }
                _ => globs.included.push(Glob::new(pattern)),
            }
        }
        globs
    }

    /// With nothing but exclusions, everything else matches.
    pub fn or_everything_else(mut self) -> Self {
        let has_excluded = !self.excluded.is_empty() || !self.excluded_paths.is_empty();
        if self.included.is_empty() && has_excluded {
            self.included.push(Glob::new("**"));
        }
        self
    }

    /// The directories, or files, that everything it matches is in.
    pub fn bases(&self) -> impl Iterator<Item = &str> {
        self.included.iter().map(|glob| glob.base.as_str())
    }

    /// The files that match, which have to be sorted. Only looks at the ones in the
    /// directories of the patterns.
    pub fn find<'f>(&self, files: &'f [String]) -> Vec<&'f String> {
        let mut bases: Vec<&str> = self.bases().collect();
        // A directory comes before what is in it.
        bases.sort_unstable();
        let mut outer: Vec<&str> = Vec::new();
        for base in bases {
            if !outer.iter().any(|dir| is_within(base, dir)) {
                outer.push(base);
            }
        }
        let mut found = Vec::new();
        for base in outer {
            let start = files.partition_point(|file| file.as_str() < base);
            let files = &files[start..];
            // Names such as `a-b` come between `a` and what is in it.
            let end = files.partition_point(|file| file.starts_with(base));
            let files = files[..end].par_iter().filter(|file| is_within(file, base));
            found.extend(files.filter(|file| self.matches(file)).collect::<Vec<_>>());
        }
        found
    }

    /// Whether a file matches. Excluding a directory excludes what is in it.
    pub fn matches(&self, path: &str) -> bool {
        let is_excluded = || {
            let parents = path.match_indices('/').map(|(end, _)| &path[..end]);
            let mut paths = parents.chain([path]);
            paths.any(|path| {
                self.excluded_paths.contains(path)
                    || self.excluded.iter().any(|glob| glob.matches(path))
            })
        };
        self.included.iter().any(|glob| glob.matches(path)) && !is_excluded()
    }
}

pub struct Glob {
    /// A name such as `[id].ts` matches itself.
    text: String,
    /// The directory that everything it matches is in.
    base: String,
    /// One for each combination of the braces, split at `/`.
    alternatives: Vec<Vec<Segment>>,
}

enum Segment {
    Globstar,
    Literal(String),
    Pattern(Vec<char>),
    Directories(Directories),
}

/// A group such as `*(a/*/|b/)`, whose options are whole directories.
struct Directories {
    is_optional: bool,
    can_repeat: bool,
    options: Vec<Vec<Segment>>,
}

impl Glob {
    pub fn new(pattern: &str) -> Self {
        let text = pattern.strip_prefix("./").unwrap_or(pattern).to_string();
        let pattern: Vec<char> = pattern.chars().collect();
        let alternatives = expand_braces(&pattern);
        let alternatives = alternatives.iter().map(|pattern| find_segments(pattern));
        let alternatives: Vec<Vec<Segment>> = alternatives.collect();
        Self {
            text,
            base: find_base(&alternatives),
            alternatives,
        }
    }

    /// The directory that everything it matches is in.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Whether it only matches the path that is its base.
    fn is_path(&self) -> bool {
        let is_literal = |segment: &Segment| matches!(segment, Segment::Literal(_));
        self.alternatives.len() == 1 && self.alternatives[0].iter().all(is_literal)
    }

    pub fn matches(&self, path: &str) -> bool {
        if self.text == path {
            return true;
        }
        // Most files aren't in it, so check that first.
        if !is_within(path, &self.base) {
            return false;
        }
        let path: Vec<&str> = path.split('/').collect();
        let mut alternatives = self.alternatives.iter();
        alternatives.any(|segments| matches_segments(segments, &path))
    }
}

/// Whether the path is the directory, or in it.
fn is_within(path: &str, dir: &str) -> bool {
    let rest = path.strip_prefix(dir);
    rest.is_some_and(|rest| dir.is_empty() || rest.is_empty() || rest.starts_with('/'))
}

/// The literal segments that all alternatives start with.
fn find_base(alternatives: &[Vec<Segment>]) -> String {
    let literal = |segments: &[Segment], index: usize| match segments.get(index) {
        Some(Segment::Literal(text)) => Some(text.clone()),
        _ => None,
    };
    let mut base = Vec::new();
    while let Some(text) = alternatives
        .first()
        .and_then(|first| literal(first, base.len()))
    {
        let index = base.len();
        if !alternatives
            .iter()
            .all(|other| literal(other, index).as_ref() == Some(&text))
        {
            break;
        }
        base.push(text);
    }
    base.join("/")
}

fn find_segments(pattern: &[char]) -> Vec<Segment> {
    let mut segments = Vec::new();
    for mut part in split(pattern, '/') {
        while let Some((directories, rest)) = Directories::find(part) {
            segments.push(Segment::Directories(directories));
            part = rest;
        }
        if !matches!(part, [] | ['.']) {
            segments.push(Segment::new(part));
        }
    }
    segments
}

impl Directories {
    /// Returns what comes after the group too.
    fn find(pattern: &[char]) -> Option<(Self, &[char])> {
        let [kind @ ('*' | '+' | '?' | '@'), '(', ..] = pattern else {
            return None;
        };
        let end = find_end(pattern, 1)?;
        let options = split(&pattern[2..end], '|');
        if !options.iter().all(|option| option.ends_with(&['/'])) {
            return None;
        }
        let directories = Self {
            is_optional: matches!(kind, '*' | '?'),
            can_repeat: matches!(kind, '*' | '+'),
            options: options.into_iter().map(find_segments).collect(),
        };
        Some((directories, &pattern[end + 1..]))
    }

    /// Whether these, and then the rest of the pattern, match.
    fn matches(&self, rest: &[Segment], path: &[&str]) -> bool {
        let mut options = self.options.iter().filter(|option| !option.is_empty());
        self.is_optional && matches_segments(rest, path)
            || options.any(|option| {
                // Each segment is a directory, as `**` makes little sense here.
                let Some((dirs, path)) = path.split_at_checked(option.len()) else {
                    return false;
                };
                matches_segments(option, dirs)
                    && (matches_segments(rest, path) || self.can_repeat && self.matches(rest, path))
            })
    }
}

impl Segment {
    fn new(pattern: &[char]) -> Self {
        if pattern == ['*', '*'] {
            Self::Globstar
        } else if is_dynamic(pattern) {
            Self::Pattern(pattern.to_vec())
        } else {
            let mut is_escaped = false;
            let literal = pattern.iter().filter(|char| {
                is_escaped = **char == '\\' && !is_escaped;
                !is_escaped
            });
            Self::Literal(literal.collect())
        }
    }
}

/// Whether the pattern can match more than one path.
pub fn is_glob(pattern: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    is_dynamic(&pattern) || expand_braces(&pattern).len() > 1
}

/// The patterns that the braces of one stand for.
pub fn expand(pattern: &str) -> Vec<String> {
    let pattern: Vec<char> = pattern.chars().collect();
    let expanded = expand_braces(&pattern).into_iter();
    expanded.map(|pattern| pattern.iter().collect()).collect()
}

/// Makes the special characters of a path literal.
pub fn escape(path: &str) -> String {
    let mut escaped = String::with_capacity(path.len());
    for char in path.chars() {
        if "\\*?[]{}()!+@|".contains(char) {
            escaped.push('\\');
        }
        escaped.push(char);
    }
    escaped
}

fn is_dynamic(pattern: &[char]) -> bool {
    let mut previous = None;
    pattern.iter().any(|char| {
        let is_escaped = previous == Some('\\');
        previous = if is_escaped { None } else { Some(*char) };
        !is_escaped && matches!(char, '*' | '?' | '[' | '(')
    })
}

/// Splits outside of brackets.
fn split(pattern: &[char], separator: char) -> Vec<&[char]> {
    let mut parts = Vec::new();
    let (mut start, mut depth, mut index) = (0, 0, 0);
    while index < pattern.len() {
        match pattern[index] {
            '\\' => index += 1,
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' if depth > 0 => depth -= 1,
            char if char == separator && depth == 0 => {
                parts.push(&pattern[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    parts.push(&pattern[start.min(pattern.len())..]);
    parts
}

/// The index of the bracket that closes the one at `start`.
fn find_end(pattern: &[char], start: usize) -> Option<usize> {
    let open = pattern[start];
    let close = if open == '{' { '}' } else { ')' };
    let (mut depth, mut index) = (0, start);
    while index < pattern.len() {
        match pattern[index] {
            '\\' => index += 1,
            char if char == open => depth += 1,
            char if char == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn expand_braces(pattern: &[char]) -> Vec<Vec<char>> {
    let mut index = 0;
    while index < pattern.len() {
        if pattern[index] == '\\' {
            index += 2;
            continue;
        }
        let end = (pattern[index] == '{').then(|| find_end(pattern, index));
        if let Some(end) = end.flatten() {
            let options = brace_options(&pattern[index + 1..end]);
            if options.len() > 1 {
                let rests = expand_braces(&pattern[end + 1..]);
                let mut expanded = Vec::new();
                for option in options.iter().flat_map(|option| expand_braces(option)) {
                    for rest in &rests {
                        expanded.push([&pattern[..index], &option, rest].concat());
                    }
                }
                return expanded;
            }
        }
        index += 1;
    }
    vec![pattern.to_vec()]
}

/// The options of `{a,b}` or `{1..3}`.
fn brace_options(content: &[char]) -> Vec<Vec<char>> {
    let options = split(content, ',');
    if options.len() == 1 {
        let content: String = content.iter().collect();
        let range = content.split_once("..");
        let range = range.and_then(|(start, end)| Some((start.parse().ok()?, end.parse().ok()?)));
        if let Some((start, end)) = range {
            let range: std::ops::RangeInclusive<u16> = start..=end;
            return range.map(|n| n.to_string().chars().collect()).collect();
        }
    }
    options.into_iter().map(<[char]>::to_vec).collect()
}

fn matches_segments(pattern: &[Segment], path: &[&str]) -> bool {
    let Some((first, rest)) = pattern.split_first() else {
        return path.is_empty();
    };
    if let Segment::Directories(directories) = first {
        return directories.matches(rest, path);
    }
    if matches!(first, Segment::Globstar) {
        if rest.is_empty() {
            return !path.is_empty();
        }
        return (0..path.len()).any(|skipped| matches_segments(rest, &path[skipped..]));
    }
    let Some((name, path)) = path.split_first() else {
        return false;
    };
    let is_match = match first {
        Segment::Literal(literal) => literal == name,
        Segment::Pattern(pattern) => {
            matches_name(pattern, &name.chars().collect::<Vec<_>>()) && !name.is_empty()
        }
        Segment::Globstar | Segment::Directories(_) => unreachable!(),
    };
    is_match && matches_segments(rest, path)
}

fn matches_name(pattern: &[char], name: &[char]) -> bool {
    let Some((&first, rest)) = pattern.split_first() else {
        return name.is_empty();
    };
    let group = match first {
        '(' => Some(('@', 0)),
        '@' | '!' | '+' | '*' | '?' if rest.first() == Some(&'(') => Some((first, 1)),
        _ => None,
    };
    if let Some((kind, start)) = group {
        if let Some(end) = find_end(pattern, start) {
            let options = split(&pattern[start + 1..end], '|');
            return matches_group(kind, &options, &pattern[end + 1..], name);
        }
    }
    match first {
        '*' => (0..=name.len()).any(|skipped| matches_name(rest, &name[skipped..])),
        '?' => !name.is_empty() && matches_name(rest, &name[1..]),
        '[' => match_class(rest, name)
            .is_some_and(|(is_match, rest)| is_match && matches_name(rest, &name[1..])),
        '\\' if !rest.is_empty() => {
            name.first() == rest.first() && matches_name(&rest[1..], &name[1..])
        }
        char => name.first() == Some(&char) && matches_name(rest, &name[1..]),
    }
}

fn matches_group(kind: char, options: &[&[char]], rest: &[char], name: &[char]) -> bool {
    let is_option = |name: &[char]| options.iter().any(|option| matches_name(option, name));
    if matches!(kind, '?' | '*') && matches_name(rest, name) {
        return true;
    }
    (0..=name.len()).any(|end| {
        let (start, remaining) = name.split_at(end);
        match kind {
            '!' => !is_option(start) && matches_name(rest, remaining),
            '*' | '+' => {
                end > 0
                    && is_option(start)
                    && (matches_name(rest, remaining)
                        || matches_group(kind, options, rest, remaining))
            }
            _ => is_option(start) && matches_name(rest, remaining),
        }
    })
}

/// Matches `a-z]...`, and returns what comes after the class.
fn match_class<'a>(pattern: &'a [char], name: &[char]) -> Option<(bool, &'a [char])> {
    let name = name.first()?;
    let is_negated = matches!(pattern.first(), Some('!' | '^'));
    let class = &pattern[usize::from(is_negated)..];
    let end = class.iter().skip(1).position(|char| *char == ']')? + 1;
    let mut chars = &class[..end];
    let mut is_match = false;
    while let Some((&start, rest)) = chars.split_first() {
        if let ['-', last, rest @ ..] = rest {
            is_match |= (start..=*last).contains(name);
            chars = rest;
        } else {
            is_match |= start == *name;
            chars = rest;
        }
    }
    Some((is_match != is_negated, &class[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_files() {
        let files = [
            "a-b/c.js", "a.js", "a/b/c.js", "a/c.js", "a/c.ts", "b.js", "c",
        ];
        let mut files = files.map(String::from);
        files.sort_unstable();
        let cases: [(&[&str], &str); 6] = [
            (&["a/**/*.js"], "a/b/c.js a/c.js"),
            (&["a/b/*.js", "a/*.js", "a/**"], "a/b/c.js a/c.js a/c.ts"),
            (&["c", "a.js"], "a.js c"),
            (&["*/*.js", "!a"], "a-b/c.js"),
            (&["**", "!a/b", "!*.js", "!c"], "a-b/c.js a/c.js a/c.ts"),
            (&["d/*"], ""),
        ];
        for (patterns, expected) in cases {
            let found = Globs::new(patterns).find(&files).into_iter();
            let found: Vec<&str> = found.map(String::as_str).collect();
            assert_eq!(found.join(" "), expected, "{patterns:?}");
        }
    }

    #[test]
    fn matches_paths() {
        let cases = [
            ("**/*.ts", "a.ts", true),
            ("**/*.ts", "a/.b/c.ts", true),
            ("*.ts", "a/b.ts", false),
            ("a/**", "a/b/c", true),
            ("a/**", "a", false),
            ("a/**/b", "a/b", true),
            ("./a/./b", "a/b", true),
            ("{a,b/{c,d}}.{js,ts}", "b/d.ts", true),
            ("{a,b/{c,d}}.{js,ts}", "b/a.ts", false),
            ("a{1..3}", "a2", true),
            ("!(a|b).js", "c.js", true),
            ("!(a|b).js", "a.js", false),
            ("**/!(*.d).ts", "x/a.d.ts", false),
            ("**/!(*.d).ts", "x/a.ts", true),
            ("@(a|b)?(c).js", "bc.js", true),
            ("+(ab).js", "abab.js", true),
            ("+(ab).js", ".js", false),
            ("*.?(c|m)[jt]s", "a.mts", true),
            ("a/*(b/*/|c/)d.js", "a/d.js", true),
            ("a/*(b/*/|c/)d.js", "a/c/b/x/d.js", true),
            ("a/*(b/*/|c/)d.js", "a/b/d.js", false),
            ("+(b/*/)d.js", "b/x/b/y/d.js", true),
            ("+(b/*/)d.js", "d.js", false),
            ("@(b/)d.js", "b/b/d.js", false),
            ("[!a-c].js", "d.js", true),
            ("[!a-c].js", "b.js", false),
            ("(a|b)/c", "a/c", true),
            ("(a)/[id].ts", "(a)/[id].ts", true),
            (r"\[id\]/*.ts", "[id]/a.ts", true),
        ];
        for (pattern, path, expected) in cases {
            assert_eq!(
                Glob::new(pattern).matches(path),
                expected,
                "{pattern} {path}"
            );
        }
        assert!(Glob::new(&escape("a[b](c)!")).matches("a[b](c)!"));
    }

    #[test]
    fn excludes_directories() {
        let globs = Globs::new(["**/*.js!", "!a/b", "!**/*.test.js"]);
        assert!(globs.matches("a/c.js"));
        assert!(!globs.matches("a/b/c.js"));
        assert!(!globs.matches("a/c.test.js"));
    }
}
