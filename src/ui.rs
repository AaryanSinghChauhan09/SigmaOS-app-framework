//! Declarative widget-tree DSL parser.
//!
//! A `.ui` file describes a widget tree with nested brace blocks:
//!
//! ```text
//! # comment
//! window "My App" {
//!   vbox {
//!     label "Welcome"
//!     button "OK" disabled
//!     entry "name" password
//!     listbox {
//!       item "One"
//!       item "Two"
//!     }
//!   }
//!   dialog "About" "Version 1.0"
//! }
//! ```
//!
//! Widget kinds: `window`/`container`, `vbox`, `hbox`, `grid`
//! (`columns=N` attr, row-major placement), `button`, `label`,
//! `entry`, `listbox` (with `item` children), `dialog`.
//! Flags: `disabled`, `password`, `selected`, `open`. Attributes: `key=value`.

use crate::layout::{LayoutBox, LayoutGrid, Orientation};
use crate::widgets::{Dialog, Entry, ListBox};
use crate::{AccessibilityNode, Button, Container, Label, Widget, WidgetId};
use std::fmt;

/// Errors produced while parsing a `.ui` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiError {
    /// Unexpected end of input while a block was open.
    UnclosedBlock,
    /// A `}` appeared with no matching `{`.
    StrayClose,
    /// Unknown widget kind or malformed line.
    BadLine(String),
    /// `grid` used without a valid `columns` attribute.
    BadGrid,
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnclosedBlock => write!(f, "unclosed block: missing '}}'"),
            Self::StrayClose => write!(f, "unexpected '}}'"),
            Self::BadLine(l) => write!(f, "malformed line: {l}"),
            Self::BadGrid => write!(f, "grid requires columns=N (>= 1)"),
        }
    }
}

impl std::error::Error for UiError {}

/// A parsed widget tree plus the number of widgets it contains.
pub struct UiTree {
    /// Root widget.
    pub root: Box<dyn Widget>,
    /// Total widget count (including containers).
    pub widget_count: usize,
}

struct Parser<'a> {
    lines: Vec<&'a str>,
    pos: usize,
    next_id: WidgetId,
    count: usize,
}

/// Tokenized widget line: positional args, `key=value` attrs, flags.
struct Spec {
    positional: Vec<String>,
    attrs: Vec<(String, String)>,
    flags: Vec<String>,
    has_block: bool,
}

impl<'a> Parser<'a> {
    fn alloc(&mut self) -> WidgetId {
        let id = self.next_id;
        self.next_id += 1;
        self.count += 1;
        id
    }

    /// Split a line into bare words and quoted strings.
    fn tokenize(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    let mut s = String::new();
                    for c2 in chars.by_ref() {
                        if c2 == '"' {
                            break;
                        }
                        s.push(c2);
                    }
                    out.push(format!("\"{s}\""));
                }
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    fn unquote(tok: &str) -> String {
        tok.strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(tok)
            .to_string()
    }

    /// Next content line (skips blanks/comments), as (lineno, text).
    fn next_content(&mut self) -> Option<(usize, String)> {
        while self.pos < self.lines.len() {
            let raw = self.lines[self.pos];
            self.pos += 1;
            let t = raw.trim();
            if !t.is_empty() && !t.starts_with('#') {
                return Some((self.pos, t.to_string()));
            }
        }
        None
    }

    /// Tokenize a widget line into a Spec.
    fn spec(line: &str) -> Result<(String, Spec), UiError> {
        let toks = Self::tokenize(line);
        if toks.is_empty() {
            return Err(UiError::BadLine(line.to_string()));
        }
        let kind = toks[0].clone();
        let mut spec = Spec {
            positional: Vec::new(),
            attrs: Vec::new(),
            flags: Vec::new(),
            has_block: line.trim_end().ends_with('{'),
        };
        for a in &toks[1..] {
            let a = Self::unquote(a);
            if let Some((k, v)) = a.split_once('=') {
                spec.attrs.push((k.to_string(), v.to_string()));
            } else if matches!(a.as_str(), "disabled" | "password" | "selected" | "open") {
                spec.flags.push(a);
            } else {
                spec.positional.push(a);
            }
        }
        Ok((kind, spec))
    }

    /// Parse the file: exactly one top-level widget.
    fn parse_all(&mut self) -> Result<UiTree, UiError> {
        let (_, line) = self
            .next_content()
            .ok_or(UiError::BadLine("empty file".into()))?;
        let root = self.widget_from(line)?;
        if let Some((_, extra)) = self.next_content() {
            return Err(UiError::BadLine(extra));
        }
        Ok(UiTree {
            root,
            widget_count: self.count,
        })
    }

    /// Build a widget from a content line already consumed.
    fn widget_from(&mut self, line: String) -> Result<Box<dyn Widget>, UiError> {
        if line == "}" {
            return Err(UiError::StrayClose);
        }
        let (kind, spec) = Self::spec(&line)?;
        let id = self.alloc();
        let mut children: Vec<Box<dyn Widget>> = Vec::new();
        if spec.has_block {
            self.block_children(&mut children)?;
        }
        self.build(kind, spec, id, children)
    }

    /// Consume lines until `}`, collecting child widgets.
    /// `item "text"` lines are kept as Label widgets for listbox to fold.
    fn block_children(&mut self, out: &mut Vec<Box<dyn Widget>>) -> Result<(), UiError> {
        loop {
            let (_, line) = self.next_content().ok_or(UiError::UnclosedBlock)?;
            if line == "}" {
                return Ok(());
            }
            out.push(self.widget_from(line)?);
        }
    }

    /// Construct the concrete widget.
    fn build(
        &mut self,
        kind: String,
        spec: Spec,
        id: WidgetId,
        children: Vec<Box<dyn Widget>>,
    ) -> Result<Box<dyn Widget>, UiError> {
        let p = &spec.positional;
        Ok(match kind.as_str() {
            "window" | "container" => {
                let mut c = Container::new(id, p.first().cloned().unwrap_or_default());
                for ch in children {
                    c.add_child(ch);
                }
                Box::new(c)
            }
            "vbox" | "hbox" => {
                let orient = if kind == "vbox" {
                    Orientation::Vertical
                } else {
                    Orientation::Horizontal
                };
                let mut b = LayoutBox::new(id, orient);
                if let Some((_, s)) = spec.attrs.iter().find(|(k, _)| k == "spacing") {
                    if let Ok(v) = s.parse() {
                        b.spacing = v;
                    }
                }
                for ch in children {
                    b.add(ch);
                }
                Box::new(b)
            }
            "grid" => {
                let cols = spec
                    .attrs
                    .iter()
                    .find(|(k, _)| k == "columns")
                    .and_then(|(_, v)| v.parse::<usize>().ok())
                    .filter(|c| *c >= 1)
                    .ok_or(UiError::BadGrid)?;
                let mut g = LayoutGrid::new(id, cols);
                for (i, ch) in children.into_iter().enumerate() {
                    g.attach(i % cols, i / cols, ch);
                }
                Box::new(g)
            }
            "button" => {
                let mut b = Button::new(id, p.first().cloned().unwrap_or_default());
                b.enabled = !spec.flags.iter().any(|f| f == "disabled");
                Box::new(b)
            }
            "label" => Box::new(Label::new(id, p.first().cloned().unwrap_or_default())),
            "entry" => {
                let mut e = Entry::new(id, p.first().cloned().unwrap_or_default());
                e.password_mode = spec.flags.iter().any(|f| f == "password");
                if let Some(v) = p.get(1) {
                    e.set_value(v.clone());
                }
                Box::new(e)
            }
            "listbox" => {
                let mut l = ListBox::new(id);
                for ch in children {
                    // `item` lines were parsed as labels carrying the text.
                    if let Some(text) = label_text(&*ch) {
                        l.add_item(text);
                    }
                }
                if spec.flags.iter().any(|f| f == "selected") {
                    l.select(0);
                }
                Box::new(l)
            }
            "dialog" => {
                let mut d = Dialog::new(
                    id,
                    p.first().cloned().unwrap_or_default(),
                    p.get(1).cloned().unwrap_or_default(),
                );
                if spec.flags.iter().any(|f| f == "open") {
                    d.show();
                }
                Box::new(d)
            }
            "item" => {
                // Handled inside listbox blocks; standalone item → label.
                Box::new(Label::new(id, p.first().cloned().unwrap_or_default()))
            }
            other => return Err(UiError::BadLine(format!("unknown widget '{other}'"))),
        })
    }
}

/// Extract the text of a Label widget (used for listbox `item` folding).
fn label_text(w: &dyn Widget) -> Option<String> {
    // Labels render as "[Label: text]"; use the accessibility label instead.
    let node = w.accessibility_node();
    if node.role == "label" {
        Some(node.label)
    } else {
        None
    }
}

/// Parse a `.ui` file into a widget tree.
pub fn parse(text: &str) -> Result<UiTree, UiError> {
    let mut p = Parser {
        lines: text.lines().collect(),
        pos: 0,
        next_id: 1,
        count: 0,
    };
    p.parse_all()
}

/// Collect accessibility nodes depth-first from a widget tree.
pub fn a11y_tree(widget: &dyn Widget, out: &mut Vec<AccessibilityNode>) {
    out.push(widget.accessibility_node());
    for child in widget.children() {
        a11y_tree(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_tree() {
        let t = parse(
            r#"
window "App" {
  vbox {
    label "Hi"
    button "OK"
  }
}
"#,
        )
        .unwrap();
        assert_eq!(t.widget_count, 4);
        assert!(t.root.render().contains("App"));
    }

    #[test]
    fn listbox_items() {
        let t = parse("listbox {\n item \"A\"\n item \"B\"\n}\n").unwrap();
        assert!(t.root.render().contains("ListBox"));
    }

    #[test]
    fn grid_places_row_major() {
        let t =
            parse("grid columns=2 {\n button \"A\"\n button \"B\"\n button \"C\"\n}\n").unwrap();
        assert!(t.root.render().contains("Grid"));
    }

    #[test]
    fn bad_kind_fails() {
        assert!(parse("frobnicate \"x\"\n").is_err());
    }

    #[test]
    fn unclosed_block_fails() {
        assert!(parse("vbox {\n label \"x\"\n").is_err());
    }

    #[test]
    fn a11y_walks_tree() {
        let t = parse("window \"W\" {\n button \"B\"\n}\n").unwrap();
        let mut nodes = Vec::new();
        a11y_tree(&*t.root, &mut nodes);
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().any(|n| n.role == "button"));
    }
}
