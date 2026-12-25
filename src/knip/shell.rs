//! Parses shell scripts, as far as needed to know which commands they run.
//! Like the parser of Knip, it makes the best of what isn't valid.

/// Scripts nested deeper than this are left alone.
const MAX_DEPTH: usize = 60;

pub type Script = Vec<Node>;

#[derive(Debug)]
pub enum Node {
    Command(Command),
    /// These run one after another, or not at all.
    List(Vec<Node>),
    /// Each of these runs in a shell of its own.
    Isolated(Vec<Node>),
    Function {
        name: String,
        body: Box<Node>,
    },
    /// `$(script)`, outside of a command.
    Substitution(Script),
}

#[derive(Debug, Default)]
pub struct Command {
    /// `NAME=value` in front of the command.
    pub assignments: Vec<(String, Word)>,
    pub name: Option<Word>,
    pub args: Vec<Word>,
    /// `$(script)` anywhere in the command.
    pub substitutions: Vec<Script>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub text: String,
    /// The text without quotes. Expansions stay as they are.
    pub value: String,
    /// Has no quotes, expansions or globs.
    pub is_plain: bool,
}

pub fn parse(source: &str) -> Script {
    let mut parser = Parser::new(source, 0);
    let script = parser.list(&[]);
    match parser.is_too_deep {
        true => Script::new(),
        false => script,
    }
}

struct Parser<'s> {
    source: &'s str,
    position: usize,
    depth: usize,
    is_too_deep: bool,
    /// Where the line with a here-document ends, and where its text does.
    here_document: Option<(usize, usize)>,
    /// What was found in the current word.
    substitutions: Vec<Script>,
}

const DECLARATIONS: [&str; 5] = ["declare", "export", "local", "readonly", "typeset"];

const REDIRECTS: [&str; 12] = [
    "&>>", "&>", "<<<", "<<-", "<<", "<>", "<&", "<", ">>", ">&", ">|", ">",
];

fn is_blank(char: char) -> bool {
    matches!(char, ' ' | '\t' | '\r')
}

fn is_name(char: char) -> bool {
    char.is_ascii_alphanumeric() || char == '_'
}

impl<'s> Parser<'s> {
    fn new(source: &'s str, depth: usize) -> Self {
        Self {
            source,
            position: 0,
            depth,
            is_too_deep: depth > MAX_DEPTH,
            here_document: None,
            substitutions: Vec::new(),
        }
    }

    fn rest(&self) -> &'s str {
        &self.source[self.position..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn at(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    fn eat(&mut self, text: &str) -> bool {
        let is_there = self.at(text);
        if is_there {
            self.position += text.len();
        }
        is_there
    }

    fn next(&mut self) -> Option<char> {
        let char = self.peek()?;
        self.position += char.len_utf8();
        Some(char)
    }

    fn new_line(&mut self) {
        match self.here_document.take() {
            Some((line_end, end)) if line_end == self.position => self.position = end,
            other => {
                self.here_document = other;
                self.position += 1;
            }
        }
    }

    fn skip_blanks(&mut self) {
        loop {
            if !self.eat("\\\n") && !self.eat("\\\r\n") {
                match self.peek() {
                    Some(char) if is_blank(char) => self.position += 1,
                    Some('#') => {
                        let rest = self.rest();
                        self.position += rest.find('\n').unwrap_or(rest.len());
                    }
                    _ => return,
                }
            }
        }
    }

    fn skip_lines(&mut self) {
        self.skip_blanks();
        while self.peek() == Some('\n') {
            self.new_line();
            self.skip_blanks();
        }
    }

    /// The next word, if it can only be a reserved word or the name of a command.
    fn keyword(&self) -> &'s str {
        let rest = self.rest();
        let is_end = |char: char| char.is_whitespace() || ";&|<>()".contains(char);
        &rest[..rest.find(is_end).unwrap_or(rest.len())]
    }

    fn eat_keyword(&mut self, keyword: &str) -> bool {
        self.keyword() == keyword && self.eat(keyword)
    }

    /// Reads statements up to one of the reserved words, or something else that
    /// can't start a command.
    fn list(&mut self, ends: &[&str]) -> Vec<Node> {
        let mut nodes = Vec::new();
        self.depth += 1;
        self.is_too_deep |= self.depth > MAX_DEPTH;
        while !self.is_too_deep {
            self.skip_lines();
            let is_end = ends.contains(&self.keyword()) || self.at(";;") || self.at(";&");
            if is_end || self.peek().is_none_or(|char| ")&|".contains(char)) && !self.at("&>") {
                break;
            }
            if self.eat(";") {
                continue;
            }
            let start = self.position;
            let node = self.and_or();
            self.skip_blanks();
            let is_background = self.at("&") && !self.at("&&") && self.eat("&");
            let is_end = self.at(";;") || self.at(";&");
            let is_separated = is_background || !is_end && self.eat(";") || self.at("\n");
            nodes.extend(match is_background {
                true => node.map(|node| Node::Isolated(vec![node])),
                false => node,
            });
            if !is_separated || self.position == start {
                break;
            }
        }
        self.depth -= 1;
        nodes
    }

    fn and_or(&mut self) -> Option<Node> {
        let first = self.pipeline()?;
        let mut nodes = vec![first];
        self.skip_blanks();
        while self.eat("&&") || self.eat("||") {
            self.skip_lines();
            nodes.extend(self.pipeline());
            self.skip_blanks();
        }
        match nodes.len() {
            1 => nodes.pop(),
            _ => Some(Node::List(nodes)),
        }
    }

    fn pipeline(&mut self) -> Option<Node> {
        self.skip_blanks();
        loop {
            if self.eat_keyword("time") {
                self.skip_blanks();
                self.eat_keyword("-p");
            } else if !self.eat_keyword("!") {
                break;
            }
            self.skip_blanks();
        }
        let first = self.command()?;
        let mut nodes = vec![first];
        self.skip_blanks();
        let mut is_piped = false;
        while !self.at("||") && (self.eat("|&") || self.eat("|")) {
            is_piped = true;
            self.skip_lines();
            nodes.extend(self.command());
            self.skip_blanks();
        }
        match is_piped {
            true => Some(Node::Isolated(nodes)),
            false => nodes.pop(),
        }
    }

    fn command(&mut self) -> Option<Node> {
        let Some(node) = self.compound() else {
            return self.simple_command();
        };
        let mut nodes = vec![node];
        self.skip_blanks();
        while self.redirect() {
            self.skip_blanks();
        }
        nodes.extend(self.take_substitutions());
        match nodes.len() {
            1 => nodes.pop(),
            _ => Some(Node::List(nodes)),
        }
    }

    fn take_substitutions(&mut self) -> impl Iterator<Item = Node> {
        let substitutions = std::mem::take(&mut self.substitutions);
        substitutions.into_iter().map(Node::Substitution)
    }

    fn compound(&mut self) -> Option<Node> {
        if self.at("((") {
            let start = self.position;
            self.position += 2;
            if self.arithmetic() {
                return Some(Node::List(self.take_substitutions().collect()));
            }
            self.position = start;
            self.substitutions.clear();
        }
        if self.eat("(") {
            let nodes = self.list(&[]);
            self.eat(")");
            return Some(Node::Isolated(vec![Node::List(nodes)]));
        }
        let keyword = self.keyword();
        let function = match keyword {
            "if" | "while" | "until" | "for" | "select" | "case" | "{" | "[[" | "coproc" => None,
            "function" => {
                self.position += keyword.len();
                self.skip_blanks();
                let name = self.keyword();
                self.position += name.len();
                Some(name)
            }
            name => {
                let start = self.position;
                self.position += name.len();
                self.skip_blanks();
                let is_name = !name.is_empty() && !name.contains(['$', '=', '"', '\'', '`', '\\']);
                let is_function = is_name && self.eat("(") && {
                    self.skip_blanks();
                    self.at(")")
                };
                if !is_function {
                    self.position = start;
                    return None;
                }
                self.position = start + name.len();
                Some(name)
            }
        };
        if let Some(name) = function {
            self.skip_blanks();
            if self.eat("(") {
                self.skip_blanks();
                self.eat(")");
            }
            self.skip_lines();
            return Some(Node::Function {
                name: name.to_string(),
                body: Box::new(self.command().unwrap_or(Node::List(Vec::new()))),
            });
        }
        self.position += keyword.len();
        Some(match keyword {
            "{" => {
                let nodes = self.list(&["}"]);
                self.eat_keyword("}");
                Node::List(nodes)
            }
            "if" => {
                let mut nodes = Vec::new();
                loop {
                    nodes.extend(self.list(&["then", "elif", "else", "fi"]));
                    let is_more = ["then", "elif", "else"]
                        .iter()
                        .any(|keyword| self.eat_keyword(keyword));
                    if !is_more {
                        break;
                    }
                }
                self.eat_keyword("fi");
                Node::List(nodes)
            }
            "while" | "until" => {
                let mut nodes = self.list(&["do", "done"]);
                nodes.extend(self.body());
                Node::List(nodes)
            }
            "for" | "select" => {
                self.skip_blanks();
                if self.eat("((") {
                    self.arithmetic();
                } else {
                    self.word();
                    self.skip_lines();
                    if self.eat_keyword("in") {
                        self.skip_blanks();
                        while self.word().is_some() {
                            self.skip_blanks();
                        }
                    }
                }
                let mut nodes: Vec<Node> = self.take_substitutions().collect();
                self.skip_blanks();
                self.eat(";");
                self.skip_lines();
                nodes.extend(self.body());
                Node::List(nodes)
            }
            "case" => self.cases(),
            "[[" => {
                loop {
                    self.skip_lines();
                    match self.word() {
                        Some(word) if word.text == "]]" => break,
                        Some(_) => {}
                        None if self.next().is_none() => break,
                        None => {}
                    }
                }
                Node::List(self.take_substitutions().collect())
            }
            _ => {
                self.skip_blanks();
                Node::Isolated(self.command().into_iter().collect())
            }
        })
    }

    /// `do` … `done`, or `{` … `}`.
    fn body(&mut self) -> Vec<Node> {
        let end = match self.eat_keyword("{") {
            true => "}",
            false => {
                self.eat_keyword("do");
                "done"
            }
        };
        let nodes = self.list(&[end]);
        self.eat_keyword(end);
        nodes
    }

    fn cases(&mut self) -> Node {
        self.skip_blanks();
        self.word();
        self.skip_lines();
        self.eat_keyword("in");
        let mut nodes: Vec<Node> = self.take_substitutions().collect();
        loop {
            self.skip_lines();
            if self.eat_keyword("esac") || self.peek().is_none() {
                break;
            }
            let start = self.position;
            self.eat("(");
            loop {
                self.skip_blanks();
                self.word();
                self.skip_blanks();
                if !self.eat("|") {
                    break;
                }
            }
            nodes.extend(self.take_substitutions());
            self.eat(")");
            nodes.extend(self.list(&["esac"]));
            if !self.eat(";;&") && !self.eat(";;") {
                self.eat(";&");
            }
            if self.position == start {
                break;
            }
        }
        Node::List(nodes)
    }

    fn simple_command(&mut self) -> Option<Node> {
        let mut command = Command::default();
        let mut is_empty = true;
        loop {
            self.skip_blanks();
            if self.redirect() {
                is_empty = false;
                continue;
            }
            let is_declaration = command
                .name
                .as_ref()
                .is_some_and(|name| DECLARATIONS.contains(&name.text.as_str()));
            if command.name.is_none() || is_declaration {
                if let Some((name, value)) = self.assignment() {
                    is_empty = false;
                    if !is_declaration {
                        command.assignments.push((name, value));
                    }
                    continue;
                }
            }
            let Some(word) = self.word() else {
                break;
            };
            is_empty = false;
            match command.name {
                None => command.name = Some(word),
                Some(_) => command.args.push(word),
            }
        }
        command.substitutions = std::mem::take(&mut self.substitutions);
        (!is_empty).then_some(Node::Command(command))
    }

    /// `name=value`, `name+=value`, `name[index]=value`, or `name=(values)`.
    fn assignment(&mut self) -> Option<(String, Word)> {
        let rest = self.rest();
        let end = rest.find(|char| !is_name(char))?;
        if end == 0 || rest.starts_with(|char: char| char.is_ascii_digit()) {
            return None;
        }
        let name = &rest[..end];
        let mut after = &rest[end..];
        if after.starts_with('[') {
            after = &after[after.find(']')? + 1..];
        }
        let value = after.strip_prefix('+').unwrap_or(after).strip_prefix('=')?;
        self.position = self.source.len() - value.len();
        if self.eat("(") {
            loop {
                self.skip_lines();
                if self.word().is_none() {
                    break;
                }
            }
            self.eat(")");
            return Some((name.to_string(), Word::default()));
        }
        Some((name.to_string(), self.word().unwrap_or_default()))
    }

    /// Reads where input comes from or output goes to.
    fn redirect(&mut self) -> bool {
        let start = self.position;
        let rest = self.rest();
        let digits = rest.len()
            - rest
                .trim_start_matches(|char: char| char.is_ascii_digit())
                .len();
        self.position += digits;
        if digits == 0 && self.at("{") {
            let name = rest[1..].find(|char| !is_name(char)).unwrap_or(0);
            let is_variable = name > 0
                && rest[1 + name..].starts_with(['}'])
                && rest[2 + name..].starts_with(['<', '>']);
            if is_variable {
                self.position += name + 2;
            }
        }
        let is_descriptor = self.position > start;
        let operator = REDIRECTS.iter().find(|operator| self.at(operator));
        let is_process = !is_descriptor && (self.at("<(") || self.at(">("));
        let Some(operator) = operator
            .filter(|operator| !is_process && !(is_descriptor && operator.starts_with('&')))
        else {
            self.position = start;
            return false;
        };
        self.position += operator.len();
        self.skip_blanks();
        let target = self.word();
        if let ("<<" | "<<-", Some(delimiter)) = (*operator, target) {
            self.read_here_document(&delimiter, *operator == "<<-");
        }
        true
    }

    fn read_here_document(&mut self, delimiter: &Word, is_indented: bool) {
        let (line_end, start) = match self.here_document {
            Some(found) => found,
            None => match self.rest().find('\n') {
                Some(end) => (self.position + end, self.position + end + 1),
                None => return,
            },
        };
        let mut end = start;
        let mut next = self.source.len();
        for line in self.source[start..].split_inclusive('\n') {
            let text = line.trim_end_matches('\n');
            let text = match is_indented {
                true => text.trim_start_matches('\t'),
                false => text,
            };
            if text == delimiter.value {
                next = end + line.len();
                break;
            }
            end += line.len();
        }
        self.here_document = Some((line_end, next));
        // Quotes around the delimiter make it plain text.
        if delimiter.text == delimiter.value {
            let mut inner = Parser::new(&self.source[start..end], self.depth + 1);
            inner.quoted(&mut String::new(), None);
            self.is_too_deep |= inner.is_too_deep;
            self.substitutions.append(&mut inner.substitutions);
        }
    }

    fn word(&mut self) -> Option<Word> {
        let start = self.position;
        let mut value = String::new();
        let mut is_plain = true;
        while let Some(char) = self.peek() {
            match char {
                '\\' => {
                    self.position += 1;
                    match self.next() {
                        Some('\n') => {}
                        Some(char) => value.push(char),
                        None => value.push('\\'),
                    }
                    continue;
                }
                '\'' => {
                    self.position += 1;
                    let rest = self.rest();
                    let end = rest.find('\'').unwrap_or(rest.len());
                    value.push_str(&rest[..end]);
                    self.position += (end + 1).min(rest.len());
                }
                '"' => {
                    self.position += 1;
                    self.quoted(&mut value, Some('"'));
                }
                '$' if self.at("$'") => {
                    self.position += 2;
                    self.escaped(&mut value);
                }
                '$' if self.at("$\"") => {
                    self.position += 2;
                    self.quoted(&mut value, Some('"'));
                }
                '$' | '`' => self.expansion(&mut value),
                '<' | '>' if self.position == start || !value.is_empty() => {
                    if !self.at("<(") && !self.at(">(") {
                        break;
                    }
                    let from = self.position;
                    self.position += 2;
                    self.substitution();
                    value.push_str(&self.source[from..self.position]);
                }
                '?' | '*' | '+' | '@' | '!' if self.rest()[1..].starts_with('(') => {
                    let from = self.position;
                    self.position += 2;
                    self.skip_to(')');
                    value.push_str(&self.source[from..self.position]);
                }
                ';' | '&' | '|' | '(' | ')' | '<' | '>' => break,
                char if char.is_whitespace() => break,
                char => {
                    self.position += char.len_utf8();
                    value.push(char);
                    if !"*?[{".contains(char) {
                        continue;
                    }
                }
            }
            is_plain = false;
        }
        (self.position > start).then(|| Word {
            text: self.source[start..self.position].to_string(),
            value,
            is_plain,
        })
    }

    /// Skips to after the closing bracket.
    fn skip_to(&mut self, close: char) {
        let mut ignored = String::new();
        let mut depth = 1;
        while let Some(char) = self.peek() {
            match char {
                '\'' | '"' => {
                    self.position += 1;
                    match char {
                        '"' => self.quoted(&mut ignored, Some('"')),
                        _ => {
                            let rest = self.rest();
                            self.position += rest.find('\'').map_or(rest.len(), |end| end + 1);
                        }
                    }
                    continue;
                }
                '\\' => {
                    self.position += 1;
                }
                '$' | '`' => {
                    self.expansion(&mut ignored);
                    continue;
                }
                '(' if close == ')' => depth += 1,
                '{' if close == '}' => depth += 1,
                char if char == close => depth -= 1,
                _ => {}
            }
            self.next();
            if depth == 0 {
                return;
            }
        }
    }

    /// Reads text with expansions, up to the quote.
    fn quoted(&mut self, value: &mut String, quote: Option<char>) {
        while let Some(char) = self.peek() {
            match char {
                char if Some(char) == quote => {
                    self.position += 1;
                    return;
                }
                '\\' => {
                    self.position += 1;
                    match self.next() {
                        Some('\n') => {}
                        Some(char @ ('$' | '`' | '"' | '\\')) => value.push(char),
                        Some(char) => value.extend(['\\', char]),
                        None => value.push('\\'),
                    }
                }
                '$' | '`' => self.expansion(value),
                char => {
                    self.position += char.len_utf8();
                    value.push(char);
                }
            }
        }
    }

    /// Reads `$'text'`.
    fn escaped(&mut self, value: &mut String) {
        while let Some(char) = self.next() {
            match char {
                '\'' => return,
                '\\' => match self.next() {
                    Some('n') => value.push('\n'),
                    Some('t') => value.push('\t'),
                    Some('r') => value.push('\r'),
                    Some(char @ ('\\' | '\'' | '"' | '?')) => value.push(char),
                    Some(char) => value.extend(['\\', char]),
                    None => return,
                },
                char => value.push(char),
            }
        }
    }

    /// Reads `$name`, `${name}`, `$(script)`, `$((1 + 1))` or `` `script` ``.
    fn expansion(&mut self, value: &mut String) {
        let start = self.position;
        if self.eat("`") {
            let mut script = String::new();
            while let Some(char) = self.next() {
                match char {
                    '`' => break,
                    '\\' => match self.next() {
                        Some(char @ ('`' | '\\' | '$')) => script.push(char),
                        Some(char) => script.extend(['\\', char]),
                        None => {}
                    },
                    char => script.push(char),
                }
            }
            let mut inner = Parser::new(&script, self.depth + 1);
            let nodes = inner.list(&[]);
            self.is_too_deep |= inner.is_too_deep;
            self.substitutions.push(nodes);
        } else if self.eat("$((") {
            let count = self.substitutions.len();
            if !self.arithmetic() {
                self.position = start + 2;
                self.substitutions.truncate(count);
                self.substitution();
            }
        } else if self.eat("$(") {
            self.substitution();
        } else if self.eat("${") {
            self.skip_to('}');
        } else {
            self.position += 1;
            let rest = self.rest();
            self.position += match rest.chars().next() {
                Some(char) if char.is_ascii_digit() || "@*#?-$!".contains(char) => 1,
                _ => rest.find(|char| !is_name(char)).unwrap_or(rest.len()),
            };
        }
        value.push_str(&self.source[start..self.position]);
    }

    /// Reads the script up to `)`.
    fn substitution(&mut self) {
        let outer = std::mem::take(&mut self.substitutions);
        let script = self.list(&[]);
        self.eat(")");
        self.substitutions = outer;
        self.substitutions.push(script);
    }

    /// Skips to after `))`. Returns whether that is there.
    fn arithmetic(&mut self) -> bool {
        self.skip_to(')');
        self.source[..self.position].ends_with(')') && self.eat(")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows a script on one line, with `( )` for shells of their own.
    fn show(nodes: &[Node]) -> String {
        let nodes = nodes.iter().map(|node| match node {
            Node::Command(command) => {
                let assignments = command.assignments.iter();
                let mut parts: Vec<String> = assignments
                    .map(|(name, value)| format!("{name}={}", value.value))
                    .collect();
                let words = command.name.iter().chain(&command.args);
                parts.extend(words.map(|word| format!("<{}>", word.value)));
                let scripts = command.substitutions.iter();
                parts.extend(scripts.map(|script| format!("$({})", show(script))));
                parts.join(" ")
            }
            Node::List(nodes) => show(nodes),
            Node::Isolated(nodes) => format!("({})", show(nodes)),
            Node::Function { name, body } => {
                format!("{name}: {}", show(std::slice::from_ref(body)))
            }
            Node::Substitution(script) => format!("$({})", show(script)),
        });
        nodes.collect::<Vec<_>>().join("; ")
    }

    fn check(source: &str, expected: &str) {
        assert_eq!(show(&parse(source)), expected, "{source}");
    }

    #[test]
    fn reads_commands() {
        check(
            "bun run build && bun test",
            "<bun> <run> <build>; <bun> <test>",
        );
        check("a; b\nc || d", "<a>; <b>; <c>; <d>");
        check("A=1 B=\"x y\" node x", "A=1 B=x y <node> <x>");
        check("set FOO=1&& node x", "<set> <FOO=1>; <node> <x>");
        check("export A=1 && b", "<export>; <b>");
        check("a # b", "<a>");
        check("a \\\n  b", "<a> <b>");
    }

    #[test]
    fn reads_quotes() {
        check(r#"a "b c" 'd e' f\ g"#, "<a> <b c> <d e> <f g>");
        check(r#"a "\"b\" \$c \d""#, r#"<a> <"b" $c \d>"#);
        check(r"a $'b\n'", "<a> <b\n>");
        check("a 'it'\\''s'", "<a> <it's>");
        check("a \"b", "<a> <b>");
    }

    #[test]
    fn leaves_out_redirects() {
        check(">out node 2>err ./x.js <in", "<node> <./x.js>");
        check("a >out 2>&1 &>all b", "<a> <b>");
        check("a <<EOF\nb $(c)\nEOF\nd", "<a> $(<c>); <d>");
        check("a <<'EOF' | e\nb $(c)\nEOF\nd", "(<a>; <e>); <d>");
    }

    #[test]
    fn knows_shells_of_their_own() {
        check("(cd a && b) | c & d", "(((<cd> <a>; <b>); <c>)); <d>");
        check("(a; b); c", "(<a>; <b>); <c>");
        check("a | b", "(<a>; <b>)");
        check("a & b", "(<a>); <b>");
    }

    #[test]
    fn reads_compound_commands() {
        check(
            "if a; then b; elif c; then d; else e; fi; f",
            "<a>; <b>; <c>; <d>; <e>; <f>",
        );
        check("while a; do b; done >out; c", "<a>; <b>; <c>");
        check("for x in $(a) b; do c \"$x\"; done", "$(<a>); <c> <$x>");
        check("for (( i = 0; i < 3; i++ )); do a; done", "<a>");
        check("case $1 in s|t) a;; *) b;; esac; c", "<a>; <b>; <c>");
        check("[[ -f x && $(a) ]] && b", "$(<a>); <b>");
        check("time -p ! { a; } >out", "<a>");
        check("time", "");
        check("f() { a; }; function g { b; }; f", "f: <a>; g: <b>; <f>");
    }

    #[test]
    fn reads_substitutions() {
        check("$(npm bin)/tsc", "<$(npm bin)/tsc> $(<npm> <bin>)");
        check("a `b c`", "<a> <`b c`> $(<b> <c>)");
        check("a <(b) >(c)", "<a> <<(b)> <>(c)> $(<b>) $(<c>)");
        check(
            "a $((1 + $(b))) ${X:-$(c)}",
            "<a> <$((1 + $(b)))> <${X:-$(c)}> $(<b>) $(<c>)",
        );
        check("a \"$(b \"c d\")\"", "<a> <$(b \"c d\")> $(<b> <c d>)");
    }

    #[test]
    fn makes_the_best_of_errors() {
        check("a )", "<a>");
        check("a &&", "<a>");
        check("&& b", "");
        check("a (b); c", "<a>");
        check("if a", "<a>");
        let deep = format!("a $(({}1{}))", "(".repeat(300), ")".repeat(300));
        assert_eq!(parse(&deep).len(), 1);
        assert!(parse(&"$(".repeat(5000)).is_empty());
        assert!(parse(&"(".repeat(5000)).is_empty());
    }
}
