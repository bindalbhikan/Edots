//! The page reading calls the parsers need, on `scraper` (html5ever), with Python `ultron/core/html.py`'s meaning:
//! [`text`] joins the stripped text pieces with one space and skips script, style and template; [`text_of`] also
//! folds every run of spaces into one.

use std::sync::LazyLock;

use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};

static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("spaces"));
const SKIP: [&str; 3] = ["script", "style", "template"];

/// A CSS selector known to be valid (the parsers' own fixed selectors).
pub fn sel(css: &str) -> Selector {
    Selector::parse(css).unwrap_or_else(|e| panic!("bad selector {css}: {e}"))
}

pub fn select<'a>(el: ElementRef<'a>, css: &str) -> Vec<ElementRef<'a>> {
    el.select(&sel(css)).collect()
}

pub fn select_one<'a>(el: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    el.select(&sel(css)).next()
}

pub fn root(doc: &Html) -> ElementRef<'_> {
    doc.root_element()
}

/// The text pieces under `el`, each stripped, joined by one space.
pub fn text(el: ElementRef<'_>) -> String {
    let mut pieces = Vec::new();
    for node in el.descendants() {
        let Node::Text(t) = node.value() else { continue };
        let skipped = node
            .ancestors()
            .take_while(|a| a.id() != el.id())
            .any(|a| a.value().as_element().is_some_and(|e| SKIP.contains(&e.name())));
        if skipped {
            continue;
        }
        let t = t.trim();
        if !t.is_empty() {
            pieces.push(t);
        }
    }
    pieces.join(" ")
}

/// [`text`] with every run of spaces folded into one; "" for no element.
pub fn text_of(el: Option<ElementRef<'_>>) -> String {
    el.map(|e| SPACES.replace_all(&text(e), " ").trim().to_string())
        .unwrap_or_default()
}

/// The direct child elements, of these tags only when any are given.
pub fn children<'a>(el: ElementRef<'a>, tags: &[&str]) -> Vec<ElementRef<'a>> {
    el.children()
        .filter_map(ElementRef::wrap)
        .filter(|c| tags.is_empty() || tags.contains(&c.value().name()))
        .collect()
}

/// The next sibling element of that tag (other elements in between are passed over, as in Python).
pub fn next_sibling<'a>(el: ElementRef<'a>, tag: &str) -> Option<ElementRef<'a>> {
    el.next_siblings()
        .filter_map(ElementRef::wrap)
        .find(|s| s.value().name() == tag)
}

/// The nearest element of that tag above.
pub fn parent_of<'a>(el: ElementRef<'a>, tag: &str) -> Option<ElementRef<'a>> {
    el.ancestors()
        .filter_map(ElementRef::wrap)
        .find(|a| a.value().name() == tag)
}

pub fn attr<'a>(el: ElementRef<'a>, name: &str) -> Option<&'a str> {
    el.value().attr(name)
}
