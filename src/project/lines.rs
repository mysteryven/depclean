//! Where something is in a file.

/// In UTF-16, with lines and columns from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

pub struct Lines<'s> {
    source: &'s str,
    starts: Vec<usize>,
    /// Where each character outside of ASCII ends, and how many more bytes than
    /// units of UTF-16 there are up to there.
    extra: Vec<(usize, usize)>,
}

impl<'s> Lines<'s> {
    pub fn new(source: &'s str) -> Self {
        Self {
            source,
            starts: Vec::new(),
            extra: Vec::new(),
        }
    }

    pub fn position(&mut self, offset: u32) -> Position {
        if self.starts.is_empty() {
            self.read();
        }
        let offset = offset as usize;
        let line = self.starts.partition_point(|start| *start <= offset);
        let start = self.to_utf16(self.starts[line - 1]);
        let offset = self.to_utf16(offset);
        Position {
            offset,
            line,
            column: offset - start + 1,
        }
    }

    /// Looks at the source once, because large files have many positions.
    fn read(&mut self) {
        let breaks = self.source.match_indices('\n').map(|(at, _)| at + 1);
        self.starts = std::iter::once(0).chain(breaks).collect();
        if self.source.is_ascii() {
            return;
        }
        let mut extra = 0;
        for (at, char) in self
            .source
            .char_indices()
            .filter(|(_, char)| !char.is_ascii())
        {
            extra += char.len_utf8() - char.len_utf16();
            self.extra.push((at + char.len_utf8(), extra));
        }
    }

    fn to_utf16(&self, offset: usize) -> usize {
        let index = self.extra.partition_point(|(end, _)| *end <= offset);
        offset - index.checked_sub(1).map_or(0, |last| self.extra[last].1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_utf_16() {
        let mut lines = Lines::new("a\n😀b");
        let position = lines.position(6);
        assert_eq!((position.offset, position.line, position.column), (4, 2, 3));
    }

    #[test]
    fn finds_the_same_as_counting_from_the_start() {
        let source = "é = 1;\n\nconst 日本 = '😀😀';\r\nb\n";
        let mut lines = Lines::new(source);
        let ends = source.char_indices().map(|(at, _)| at);
        for at in ends.chain([source.len()]) {
            let before = &source[..at];
            let line = before.rsplit('\n').next().unwrap();
            let expected = Position {
                offset: before.encode_utf16().count(),
                line: before.matches('\n').count() + 1,
                column: line.encode_utf16().count() + 1,
            };
            assert_eq!(
                lines.position(u32::try_from(at).unwrap()),
                expected,
                "at {at}"
            );
        }
    }
}
