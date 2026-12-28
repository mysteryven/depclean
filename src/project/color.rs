//! Colors for terminals.

/// Leaves text as it is if there are no colors.
#[derive(Clone, Copy)]
pub struct Colors(pub bool);

impl Colors {
    pub fn title(self, text: &str) -> String {
        self.paint("1", text)
    }

    pub fn name(self, text: &str) -> String {
        self.paint("31", text)
    }

    pub fn place(self, text: &str) -> String {
        self.paint("2", text)
    }

    /// Something to run, or to write into a file.
    pub fn code(self, text: &str) -> String {
        self.paint("36", text)
    }

    pub fn warning(self, text: &str) -> String {
        self.paint("33", text)
    }

    fn paint(self, code: &str, text: &str) -> String {
        match self.0 && !text.is_empty() {
            true => format!("\u{1b}[{code}m{text}\u{1b}[0m"),
            false => text.to_string(),
        }
    }
}
