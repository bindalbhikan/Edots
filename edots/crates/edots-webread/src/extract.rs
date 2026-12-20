//! Readable text out of an HTML page, without a browser: the main content (`article`, `main`, `[role=main]`, else
//! `body`) as plain text, with Markdown-like headings (`## `), list items (`- `) and table rows (`a | b`); menus,
//! headers, footers, forms, scripts and styles left out.

use ego_tree::NodeRef;
use scraper::{ElementRef, Html, Node, Selector};

/// What was kept from a page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extracted {
    pub title: String,
    pub description: String,
    pub text: String,
    /// Little text and many scripts: the content is probably drawn by JavaScript.
    pub likely_needs_browser: bool,
}

const SKIP: &[&str] = &[
    "script", "style", "noscript", "svg", "template", "iframe", "nav", "footer", "aside", "form",
    "button", "select", "input", "textarea", "canvas", "dialog", "head", "object", "embed", "map",
];
const BLOCK: &[&str] = &[
    "p",
    "div",
    "section",
    "article",
    "main",
    "header",
    "ul",
    "ol",
    "dl",
    "dt",
    "dd",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "blockquote",
    "pre",
    "figure",
    "figcaption",
    "address",
    "details",
    "summary",
    "hr",
    "body",
];

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap_or_else(|_| Selector::parse("*").expect("the * selector parses"))
}

/// Parses `html` and keeps its readable parts.
pub fn extract(html: &str) -> Extracted {
    let doc = Html::parse_document(html);
    let first_text = |css: &str| -> String {
        doc.select(&sel(css))
            .next()
            .map(|e| collapse(&e.text().collect::<String>()))
            .unwrap_or_default()
    };
    let meta = |css: &str| -> String {
        doc.select(&sel(css))
            .next()
            .and_then(|e| e.value().attr("content"))
            .map(collapse)
            .unwrap_or_default()
    };
    let mut title = first_text("title");
    if title.is_empty() {
        title = meta(r#"meta[property="og:title"]"#);
    }
    let mut description = meta(r#"meta[name="description"]"#);
    if description.is_empty() {
        description = meta(r#"meta[property="og:description"]"#);
    }
    let root = ["article", "main", r#"[role="main"]"#, "body"]
        .iter()
        .find_map(|css| {
            doc.select(&sel(css))
                .find(|e| !collapse(&e.text().collect::<String>()).is_empty())
        })
        .or_else(|| doc.select(&sel("html")).next());
    let mut out = String::new();
    if let Some(root) = root {
        let inside_article = root.value().name() == "article";
        walk(*root, &mut out, inside_article);
    }
    let text = tidy(&out);
    let scripts = doc.select(&sel("script")).count();
    let lower_raw = html.to_ascii_lowercase();
    let likely_needs_browser = (text.chars().count() < 300 && scripts >= 3)
        || (text.chars().count() < 600
            && (lower_raw.contains("enable javascript")
                || lower_raw.contains("you need to enable js")));
    Extracted {
        title,
        description,
        text,
        likely_needs_browser,
    }
}

fn walk(node: NodeRef<'_, Node>, out: &mut String, inside_article: bool) {
    match node.value() {
        Node::Text(t) => out.push_str(t),
        Node::Element(el) => {
            let name = el.name();
            if SKIP.contains(&name)
                || el.attr("hidden").is_some()
                || el.attr("aria-hidden") == Some("true")
            {
                return;
            }
            // a page's own header (logo, menu) is left out; an article's header is its title
            if name == "header" && !inside_article {
                return;
            }
            let inside_article = inside_article || name == "article";
            match name {
                "br" => out.push('\n'),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let level = name[1..].parse::<usize>().unwrap_or(2);
                    out.push_str("\n\n");
                    out.push_str(&"#".repeat(level));
                    out.push(' ');
                    children(node, out, inside_article);
                    out.push_str("\n\n");
                }
                "li" => {
                    out.push_str("\n- ");
                    children(node, out, inside_article);
                    out.push('\n');
                }
                "tr" => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                    let cells: Vec<String> = node
                        .children()
                        .filter_map(ElementRef::wrap)
                        .filter(|c| matches!(c.value().name(), "td" | "th"))
                        .map(|c| {
                            let mut s = String::new();
                            children(*c, &mut s, inside_article);
                            collapse(&s)
                        })
                        .collect();
                    out.push_str(&cells.join(" | "));
                    out.push('\n');
                }
                "img" => {
                    if let Some(alt) = el.attr("alt").map(collapse).filter(|a| !a.is_empty()) {
                        out.push_str(&format!(" [image: {alt}] "));
                    }
                }
                "a" | "span" | "strong" | "b" | "em" | "i" | "code" | "small" | "label" | "sup"
                | "sub" | "mark" | "abbr" | "time" | "u" | "s" | "del" | "ins" | "q" | "cite" => {
                    children(node, out, inside_article);
                }
                _ if BLOCK.contains(&name) => {
                    out.push('\n');
                    children(node, out, inside_article);
                    out.push('\n');
                }
                _ => {
                    out.push(' ');
                    children(node, out, inside_article);
                    out.push(' ');
                }
            }
        }
        _ => {}
    }
}

fn children(node: NodeRef<'_, Node>, out: &mut String, inside_article: bool) {
    for c in node.children() {
        walk(c, out, inside_article);
    }
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Spaces collapsed inside each line, no blank lines in a row, list markers kept.
fn tidy(s: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in s.lines() {
        let l = collapse(line);
        if l.is_empty() || l == "-" {
            if lines.last().is_some_and(|p| !p.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        lines.push(l);
    }
    // a list item and the next one stay together: drop the blank line between two "- " lines
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        if l.is_empty()
            && out.last().is_some_and(|p: &String| p.starts_with("- "))
            && lines.get(i + 1).is_some_and(|n| n.starts_with("- "))
        {
            continue;
        }
        out.push(l.clone());
    }
    out.join("\n").trim().to_string()
}

/// A bot check or CAPTCHA page rather than the page itself.
pub fn looks_blocked(title: &str, text: &str, raw: &str) -> bool {
    let t = title.to_ascii_lowercase();
    let body = text.to_ascii_lowercase();
    let raw = raw.to_ascii_lowercase();
    const TITLES: &[&str] = &[
        "just a moment",
        "attention required",
        "access denied",
        "are you a robot",
        "security check",
        "captcha",
        "verify you are human",
        "bot check",
    ];
    const BODY: &[&str] = &[
        "verify you are human",
        "verifying you are human",
        "are you a robot",
        "not a robot",
        "press and hold",
        "unusual traffic from your computer",
        "complete the security check",
        "please complete the captcha",
        "enable cookies and reload",
    ];
    const RAW: &[&str] = &[
        "g-recaptcha",
        "h-captcha",
        "hcaptcha.com/1/api",
        "cf-challenge",
        "challenges.cloudflare.com/turnstile",
        "captcha-delivery.com",
        "/_incapsula_resource",
        "px-captcha",
    ];
    TITLES.iter().any(|m| t.contains(m))
        || (body.len() < 3_000 && BODY.iter().any(|m| body.contains(m)))
        || RAW.iter().any(|m| raw.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_article_and_drops_menus_scripts_and_footers() {
        let html = r#"<html><head><title> Kurta set | Shop </title>
            <meta name="description" content="A cotton kurta set.">
            <script>var x = 1;</script><style>p{}</style></head>
            <body><header><a href="/">Logo</a> Menu</header><nav>Home · Women · Men</nav>
            <article><header><h1>Cotton kurta set</h1></header>
              <p>Price <strong>₹1,299</strong>, sizes S to XXL.</p>
              <ul><li>Fabric: cotton</li><li>Fit: straight</li></ul>
              <table><tr><th>Size</th><th>Bust</th></tr><tr><td>M</td><td>38</td></tr></table>
              <img src="a.jpg" alt="Front view"><div hidden>secret</div>
            </article>
            <aside>Ads</aside><footer>© 2026</footer><form><input name="q"></form></body></html>"#;
        let e = extract(html);
        assert_eq!(e.title, "Kurta set | Shop");
        assert_eq!(e.description, "A cotton kurta set.");
        assert_eq!(
            e.text,
            "# Cotton kurta set\n\nPrice ₹1,299, sizes S to XXL.\n\n- Fabric: cotton\n- Fit: straight\n\nSize | Bust\nM | 38\n\n[image: Front view]"
        );
        for gone in ["Logo", "Women", "Ads", "©", "var x", "secret"] {
            assert!(!e.text.contains(gone), "{gone} should be left out");
        }
        assert!(!e.likely_needs_browser);
    }

    #[test]
    fn body_is_used_when_there_is_no_main_part() {
        let e = extract("<html><body><h2>Fees</h2><p>Commission 12%</p></body></html>");
        assert_eq!(e.text, "## Fees\n\nCommission 12%");
        assert_eq!(e.title, "");
    }

    #[test]
    fn a_script_drawn_page_says_it_needs_a_browser() {
        let html = "<html><body><div id=root></div><script src=a.js></script><script src=b.js></script><script>boot()</script><noscript>You need to enable JavaScript</noscript></body></html>";
        assert!(extract(html).likely_needs_browser);
    }

    #[test]
    fn bot_checks_are_recognised() {
        assert!(looks_blocked("Just a moment...", "", ""));
        assert!(looks_blocked(
            "Shop",
            "Please verify you are human to continue",
            ""
        ));
        assert!(looks_blocked(
            "Shop",
            "",
            r#"<div class="g-recaptcha" data-sitekey="x"></div>"#
        ));
        assert!(!looks_blocked(
            "Robots and AI",
            "A long article about robot vacuums and how they map a room.",
            "<p>robots</p>"
        ));
    }
}
