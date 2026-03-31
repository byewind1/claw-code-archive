use std::fmt::Write as FmtWrite;
use std::io::{self, Write};
use std::thread;
use std::time::Duration;

use crossterm::cursor::{MoveToColumn, RestorePosition, SavePosition};
use crossterm::style::{Color, Print, ResetColor, SetForegroundColor, Stylize};
use crossterm::terminal::{Clear, ClearType};
use crossterm::{execute, queue};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::{as_24_bit_terminal_escaped, LinesWithEndings};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Spinner {
    frame_index: usize,
}

impl Spinner {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(&mut self, label: &str, out: &mut impl Write) -> io::Result<()> {
        let frame = Self::FRAMES[self.frame_index % Self::FRAMES.len()];
        self.frame_index += 1;
        queue!(
            out,
            SavePosition,
            MoveToColumn(0),
            Clear(ClearType::CurrentLine),
            SetForegroundColor(Color::Blue),
            Print(format!("{frame} {label}")),
            ResetColor,
            RestorePosition
        )?;
        out.flush()
    }

    pub fn finish(&mut self, label: &str, out: &mut impl Write) -> io::Result<()> {
        self.frame_index = 0;
        execute!(
            out,
            MoveToColumn(0),
            Clear(ClearType::CurrentLine),
            SetForegroundColor(Color::Green),
            Print(format!("✔ {label}\n")),
            ResetColor
        )?;
        out.flush()
    }
}

#[derive(Debug)]
pub struct TerminalRenderer {
    syntax_set: SyntaxSet,
    theme: Theme,
}

impl Default for TerminalRenderer {
    fn default() -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let theme = ThemeSet::load_defaults()
            .themes
            .remove("base16-ocean.dark")
            .unwrap_or_default();
        Self { syntax_set, theme }
    }
}

impl TerminalRenderer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn render_markdown(&self, markdown: &str) -> String {
        let mut output = String::new();
        let parser = Parser::new_ext(markdown, Options::all());
        let mut in_code_block = false;
        let mut code_language = String::new();
        let mut code_buffer = String::new();
        let mut list_depth = 0usize;

        for event in parser {
            match event {
                Event::Start(Tag::Heading { level, .. }) => {
                    output.push('\n');
                    let prefix = match level as u8 {
                        1 => "# ",
                        2 => "## ",
                        3 => "### ",
                        _ => "#### ",
                    };
                    output.push_str(prefix);
                }
                Event::End(TagEnd::Heading(..) | TagEnd::Paragraph) => {
                    output.push_str("\n\n");
                }
                Event::Start(Tag::BlockQuote(..)) => output.push_str("│ "),
                Event::End(TagEnd::BlockQuote(..) | TagEnd::Item)
                | Event::SoftBreak
                | Event::HardBreak => output.push('\n'),
                Event::Start(Tag::List(_)) => list_depth += 1,
                Event::End(TagEnd::List(..)) => {
                    list_depth = list_depth.saturating_sub(1);
                    output.push('\n');
                }
                Event::Start(Tag::Item) => {
                    output.push_str(&"  ".repeat(list_depth.saturating_sub(1)));
                    output.push_str("• ");
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    in_code_block = true;
                    code_language = match kind {
                        CodeBlockKind::Indented => String::from("text"),
                        CodeBlockKind::Fenced(lang) => lang.to_string(),
                    };
                    code_buffer.clear();
                }
                Event::End(TagEnd::CodeBlock) => {
                    output.push_str(&self.highlight_code(&code_buffer, &code_language));
                    output.push('\n');
                    in_code_block = false;
                    code_language.clear();
                    code_buffer.clear();
                }
                Event::Code(code) => {
                    let _ = write!(output, "{}", format!("`{code}`").with(Color::Yellow));
                }
                Event::Rule => output.push_str("---\n"),
                Event::Text(text) => {
                    if in_code_block {
                        code_buffer.push_str(&text);
                    } else {
                        output.push_str(&text);
                    }
                }
                Event::Html(html) | Event::InlineHtml(html) => output.push_str(&html),
                Event::FootnoteReference(reference) => {
                    let _ = write!(output, "[{reference}]");
                }
                Event::TaskListMarker(done) => {
                    output.push_str(if done { "[x] " } else { "[ ] " });
                }
                Event::InlineMath(math) | Event::DisplayMath(math) => output.push_str(&math),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    let _ = write!(output, "[{dest_url}]");
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    let _ = write!(output, "[image:{dest_url}]");
                }
                Event::Start(
                    Tag::Paragraph
                    | Tag::Emphasis
                    | Tag::Strong
                    | Tag::Table(..)
                    | Tag::TableHead
                    | Tag::TableRow
                    | Tag::TableCell
                    | Tag::MetadataBlock(..)
                    | _,
                )
                | Event::End(
                    TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Link
                    | TagEnd::Image
                    | TagEnd::Table
                    | TagEnd::TableHead
                    | TagEnd::TableRow
                    | TagEnd::TableCell
                    | TagEnd::MetadataBlock(..)
                    | _,
                ) => {}
            }
        }

        output.trim_end().to_string()
    }

    #[must_use]
    pub fn highlight_code(&self, code: &str, language: &str) -> String {
        let syntax = self
            .syntax_set
            .find_syntax_by_token(language)
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());
        let mut syntax_highlighter = HighlightLines::new(syntax, &self.theme);
        let mut colored_output = String::new();

        for line in LinesWithEndings::from(code) {
            match syntax_highlighter.highlight_line(line, &self.syntax_set) {
                Ok(ranges) => {
                    colored_output.push_str(&as_24_bit_terminal_escaped(&ranges[..], false));
                }
                Err(_) => colored_output.push_str(line),
            }
        }

        colored_output
    }

    pub fn stream_markdown(&self, markdown: &str, out: &mut impl Write) -> io::Result<()> {
        let rendered_markdown = self.render_markdown(markdown);
        for chunk in rendered_markdown.split_inclusive(char::is_whitespace) {
            write!(out, "{chunk}")?;
            out.flush()?;
            thread::sleep(Duration::from_millis(8));
        }
        writeln!(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Spinner, TerminalRenderer};

    #[test]
    fn renders_basic_markdown_features() {
        let terminal_renderer = TerminalRenderer::new();
        let markdown_output = terminal_renderer.render_markdown("# Heading\n\n- item\n\n`code`");

        assert!(markdown_output.contains("# Heading"));
        assert!(markdown_output.contains("• item"));
        assert!(markdown_output.contains("code"));
    }

    #[test]
    fn spinner_advances_frames() {
        let mut spinner = Spinner::new();
        let mut out = Vec::new();
        spinner.tick("Working", &mut out).expect("tick succeeds");
        spinner.tick("Working", &mut out).expect("tick succeeds");

        let output = String::from_utf8_lossy(&out);
        assert!(output.contains("Working"));
    }
}
