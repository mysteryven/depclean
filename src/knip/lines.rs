//! Where something is in a file.

/// As Knip counts: in UTF-16, with lines and columns from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

pub struct Lines<'s> {
    source: &'s str,
    starts: Vec<usize>,
    is_ascii: bool,
}

impl<'s> Lines<'s> {
    pub fn new(source: &'s str) -> Self {
        Self {
            source,
            starts: Vec::new(),
            is_ascii: source.is_ascii(),
        }
    }

    pub fn position(&mut self, offset: u32) -> Position {
        if self.starts.is_empty() {
            let breaks = self.source.match_indices('\n').map(|(at, _)| at + 1);
            self.starts = std::iter::once(0).chain(breaks).collect();
        }
        let offset = offset as usize;
        let line = self.starts.partition_point(|start| *start <= offset);
        let length = |start: usize| match self.is_ascii {
            true => offset - start,
            false => self.source[start..offset].encode_utf16().count(),
        };
        Position {
            offset: length(0),
            line,
            column: length(self.starts[line - 1]) + 1,
        }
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
}
