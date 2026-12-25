//! Finds the scripts of Vue single-file components without building an AST.
//!
//! Follows the rules of `@vue/compiler-sfc`: blocks are the elements at the top
//! level, and everything but an HTML template is raw text up to its end tag.

/// Returns the code of `<script>` followed by that of `<script setup>`.
pub fn extract_scripts(source: &str) -> String {
    let mut cursor = Cursor { source, offset: 0 };
    let mut script = None;
    let mut setup = None;

    while let Some((tag, content)) = cursor.next_block() {
        // Vue ignores empty blocks, and repeated ones.
        let is_empty = content.trim().is_empty() && !tag.has_src;
        let block = if tag.is_setup {
            &mut setup
        } else {
            &mut script
        };
        if tag.name == "script" && !is_empty && block.is_none() {
            *block = Some((tag.has_src, content));
        }
    }

    // `<script setup>` can't be combined with `src`.
    if setup.is_some() {
        script = script.filter(|(has_src, _)| !has_src);
        setup = setup.filter(|(has_src, _)| !has_src);
    }
    [script, setup]
        .into_iter()
        .flatten()
        .map(|(_, content)| content)
        .collect()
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
    /// Reads the next top-level block that isn't an HTML template.
    fn next_block(&mut self) -> Option<(Tag<'a>, &'a str)> {
        while self.skip_to("<") {
            if self.rest().starts_with("<!--") {
                self.skip_past("-->")?;
                continue;
            }
            if !self.rest()[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.offset += 1;
                continue;
            }
            let tag = self.open_tag()?;
            if tag.self_closing {
                continue;
            }
            if tag.name == "template" && matches!(tag.lang, None | Some("" | "html")) {
                let start = self.offset;
                if self.skip_template().is_none() {
                    // It isn't well-formed: take the last end tag for its own.
                    self.offset = start + self.source[start..].rfind("</template>")?;
                    self.skip_past(">");
                }
                continue;
            }
            let content = self.raw_text(tag.name);
            return Some((tag, content));
        }
        None
    }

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
                self.offset += 1;
                continue;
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
    /// Without one, takes the rest of the file.
    fn raw_text(&mut self, name: &str) -> &'a str {
        let start = self.offset;
        while self.skip_to("</") {
            let end = self.offset;
            self.offset += 2;
            if self.end_tag(name) {
                return &self.source[start..end];
            }
        }
        self.offset = self.source.len();
        &self.source[start..]
    }

    /// Moves past the rest of an end tag if it is for `name`.
    fn end_tag(&mut self, name: &str) -> bool {
        let rest = self.rest();
        let is_match = rest
            .get(..name.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
            && rest[name.len()..].starts_with(|c| is_space(c) || matches!(c, '/' | '>'));
        if is_match {
            self.skip_past(">");
        }
        is_match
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
                if self.end_tag("template") {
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
