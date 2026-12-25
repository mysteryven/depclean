//! Finds the scripts of Vue single-file components without building an AST.
//!
//! Follows the rules of `@vue/compiler-sfc`: blocks are the elements at the top
//! level, and everything but an HTML template is raw text up to its end tag.

/// Returns the code of `<script>` followed by that of `<script setup>`, which
/// is how upstream joins them. Returns `None` for anything unusual, to leave it
/// to Vue's own parser.
pub fn extract_scripts(source: &str) -> Option<String> {
    let mut cursor = Cursor { source, offset: 0 };
    let mut script = None;
    let mut setup = None;

    while cursor.skip_to("<") {
        if cursor.rest().starts_with("<!--") {
            cursor.skip_past("-->")?;
            continue;
        }
        let tag = cursor.open_tag()?;
        if tag.self_closing {
            continue;
        }
        if tag.name == "template" && matches!(tag.lang, None | Some("" | "html")) {
            cursor.skip_template()?;
            continue;
        }
        let content = cursor.raw_text(tag.name)?;
        if tag.name.eq_ignore_ascii_case("script") {
            // Vue drops some of the blocks that have a `src`.
            if tag.name != "script" || tag.has_src {
                return None;
            }
            // Vue ignores empty blocks, and repeated ones.
            let block = if tag.is_setup {
                &mut setup
            } else {
                &mut script
            };
            if block.is_none() && !content.trim().is_empty() {
                *block = Some(content);
            }
        }
    }

    Some([script, setup].into_iter().flatten().collect())
}

struct Tag<'a> {
    name: &'a str,
    lang: Option<&'a str>,
    is_setup: bool,
    has_src: bool,
    self_closing: bool,
}

struct Cursor<'a> {
    source: &'a str,
    offset: usize,
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.offset..]
    }

    /// Moves to the next occurrence of `text`. Returns false if there is none.
    fn skip_to(&mut self, text: &str) -> bool {
        match self.rest().find(text) {
            Some(index) => {
                self.offset += index;
                true
            }
            None => false,
        }
    }

    fn skip_past(&mut self, text: &str) -> Option<()> {
        self.skip_to(text).then(|| self.offset += text.len())
    }

    /// Takes characters up to the first one that matches.
    fn take_until(&mut self, end: impl Fn(char) -> bool) -> Option<&'a str> {
        let rest = self.rest();
        let taken = &rest[..rest.find(end)?];
        self.offset += taken.len();
        Some(taken)
    }

    /// Reads the open tag at the cursor and moves past it.
    fn open_tag(&mut self) -> Option<Tag<'a>> {
        self.offset += 1;
        if !self.rest().starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        let mut tag = Tag {
            name: self.take_until(|c| is_space(c) || matches!(c, '/' | '>'))?,
            lang: None,
            is_setup: false,
            has_src: false,
            self_closing: false,
        };
        loop {
            self.take_until(|c| !is_space(c))?;
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.offset += 2;
                tag.self_closing = true;
                return Some(tag);
            }
            if rest.starts_with('>') {
                self.offset += 1;
                return Some(tag);
            }
            if rest.starts_with(['/', '=']) {
                return None;
            }

            let name = self.take_until(|c| is_space(c) || matches!(c, '/' | '>' | '='))?;
            let after_name = self.offset;
            self.take_until(|c| !is_space(c))?;
            let mut value = None;
            if self.rest().starts_with('=') {
                self.offset += 1;
                self.take_until(|c| !is_space(c))?;
                value = Some(match self.rest().chars().next()? {
                    quote @ ('"' | '\'') => {
                        self.offset += 1;
                        let value = self.take_until(|c| c == quote)?;
                        self.offset += 1;
                        value
                    }
                    _ => self.take_until(|c| is_space(c) || c == '>')?,
                });
            } else {
                self.offset = after_name;
            }
            match name {
                "lang" => tag.lang = value,
                "setup" => tag.is_setup = true,
                "src" => tag.has_src = true,
                _ => {}
            }
        }
    }

    /// Takes the text up to the end tag for `name`, and moves past the tag.
    fn raw_text(&mut self, name: &str) -> Option<&'a str> {
        let start = self.offset;
        loop {
            self.skip_to("</").then_some(())?;
            let end = self.offset;
            self.offset += 2;
            if self.end_tag(name)? {
                return Some(&self.source[start..end]);
            }
        }
    }

    /// Moves past the rest of an end tag if it is for `name`.
    fn end_tag(&mut self, name: &str) -> Option<bool> {
        let rest = self.rest();
        let is_match = rest
            .get(..name.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name));
        if !is_match {
            return Some(false);
        }
        let after = rest[name.len()..].chars().next()?;
        if after == '>' {
            self.offset += name.len() + 1;
            return Some(true);
        }
        if is_space(after) || after == '/' {
            return None;
        }
        Some(false)
    }

    /// Moves past the end tag of the template whose open tag was just read.
    fn skip_template(&mut self) -> Option<()> {
        let mut depth = 1;
        while depth > 0 {
            self.take_until(|c| matches!(c, '<' | '{'))?;
            let rest = self.rest();
            if rest.starts_with("{{") {
                self.skip_past("}}")?;
            } else if rest.starts_with("<!--") {
                self.skip_past("-->")?;
            } else if rest.starts_with("</") {
                self.offset += 2;
                if self.end_tag("template")? {
                    depth -= 1;
                }
            } else if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let tag = self.open_tag()?;
                if tag.name.eq_ignore_ascii_case("template") && !tag.self_closing {
                    depth += 1;
                }
            } else {
                self.offset += 1;
            }
        }
        Some(())
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0c')
}
