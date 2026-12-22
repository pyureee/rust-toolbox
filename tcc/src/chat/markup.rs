//! The game's HTML-like markup and its `{Name}` templates, taken apart (`HtmlDocument`, `ChatUtils`).
use crate::text;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Node<'a> { Text(&'a str), Element(Element<'a>) }
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Element<'a> { pub name: &'a str, pub attributes: Vec<(&'a str, &'a str)>, pub children: Vec<Node<'a>> }
impl<'a> Element<'a> {
    pub fn is(&self, name: &str) -> bool { self.name.eq_ignore_ascii_case(name) }
    pub fn attribute(&self, name: &str) -> &'a str { self.attributes.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map_or("", |(_, value)| value) }
}
impl Node<'_> {
    /// Everything inside without tags; escapes stay as they are.
    pub fn text(&self) -> String {
        fn collect(node: &Node, out: &mut String) {
            match node { Node::Text(text) => out.push_str(text), Node::Element(element) => element.children.iter().for_each(|child| collect(child, out)) }
        }
        let mut out = String::new();
        collect(self, &mut out);
        out
    }
    /// `GetCustomColor`: `RRGGBB`, or empty when there is none.
    pub fn color(&self) -> String {
        let Node::Element(element) = self else { return String::new() };
        let color = element.attribute("color").trim().trim_start_matches('#');
        if color.is_empty() || !color.bytes().all(|c| c.is_ascii_hexdigit()) { return String::new(); }
        // Eight digits begin with the opacity.
        format!("{:0>6}", &color[color.len().saturating_sub(6)..])
    }
}

/// Read markup the way browsers forgive it: what is not a tag is text, what is never closed ends with its parent.
pub(super) fn parse(source: &str) -> Vec<Node<'_>> {
    let mut open = vec![Element::default()];
    let (mut text_start, mut at) = (0, 0);
    while let Some(found) = source[at..].find('<') {
        let start = at + found;
        let Some((tag, end)) = tag(source, start) else { at = start + 1; continue };
        push(&mut open, source, text_start, start);
        (text_start, at) = (end, end);
        match tag {
            Tag::Open(element) if element.is("br") => add(&mut open, Node::Text("\n")),
            Tag::Open(element) if element.is("img") => add(&mut open, Node::Element(element)),
            Tag::Alone(element) => add(&mut open, Node::Element(element)),
            Tag::Open(element) => open.push(element),
            Tag::Close(name) => if let Some(level) = open.iter().skip(1).rposition(|element| element.is(name)) {
                while open.len() > level + 1 { close(&mut open); }
            },
            Tag::Comment => {}
        }
    }
    push(&mut open, source, text_start, source.len());
    while open.len() > 1 { close(&mut open); }
    open.pop().map(|root| root.children).unwrap_or_default()
}
fn add<'a>(open: &mut [Element<'a>], node: Node<'a>) { if let Some(parent) = open.last_mut() { parent.children.push(node); } }
fn push<'a>(open: &mut [Element<'a>], source: &'a str, from: usize, to: usize) { if from < to { add(open, Node::Text(&source[from..to])); } }
fn close(open: &mut Vec<Element>) { if let Some(element) = open.pop() { add(open, Node::Element(element)); } }

enum Tag<'a> { Open(Element<'a>), Alone(Element<'a>), Close(&'a str), Comment }
/// The tag at `start` and where it ends; `None` when that `<` is just a character.
fn tag(source: &str, start: usize) -> Option<(Tag<'_>, usize)> {
    let rest = &source[start + 1..];
    let bytes = source.as_bytes();
    let first = *rest.as_bytes().first()?;
    let until = |from: usize, stop: &dyn Fn(u8) -> bool| Some(from + bytes.get(from..)?.iter().position(|c| stop(*c))?);
    match first {
        b'/' => {
            let end = until(start + 2, &|c| c == b'>')?;
            Some((Tag::Close(source[start + 2..end].trim()), end + 1))
        }
        b'!' => Some((Tag::Comment, until(start + 2, &|c| c == b'>')? + 1)),
        c if c.is_ascii_alphabetic() => {
            let mut at = until(start + 1, &|c| c.is_ascii_whitespace() || matches!(c, b'>' | b'/'))?;
            let mut element = Element { name: &source[start + 1..at], ..Element::default() };
            loop {
                at = until(at, &|c| !c.is_ascii_whitespace())?;
                match bytes[at] {
                    b'>' => return Some((Tag::Open(element), at + 1)),
                    b'/' if bytes.get(at + 1) == Some(&b'>') => return Some((Tag::Alone(element), at + 2)),
                    b'/' | b'=' => { at += 1; continue; }
                    _ => {}
                }
                let name_end = until(at, &|c| c.is_ascii_whitespace() || matches!(c, b'=' | b'>'))?;
                let name = &source[at..name_end];
                at = until(name_end, &|c| !c.is_ascii_whitespace())?;
                if bytes[at] != b'=' { element.attributes.push((name, "")); continue; }
                at = until(at + 1, &|c| !c.is_ascii_whitespace())?;
                let (from, to, next) = match bytes[at] {
                    quote @ (b'"' | b'\'') => { let to = until(at + 1, &|c| c == quote)?; (at + 1, to, to + 1) }
                    _ => { let to = until(at, &|c| c.is_ascii_whitespace() || c == b'>')?; (at, to, to) }
                };
                element.attributes.push((name, &source[from..to]));
                at = next;
            }
        }
        _ => None,
    }
}

/// `UnescapeHtml`, with the game's line break too.
pub(super) fn unescape(source: &str) -> String {
    if !source.contains('&') { return source.into(); }
    text::unescape(&source.replace("&#xA;", "\n").replace("&#xA", "\n"))
}
/// `SplitDirectives`: the names and values after a system message's number. `None` when it has none.
pub(super) fn directives(parameters: &str) -> Option<Vec<(&str, &str)>> {
    let mut parts = parameters.split('\u{b}').skip(1).peekable();
    parts.peek()?;
    let mut all = vec![];
    while let (Some(name), Some(value)) = (parts.next(), parts.next()) { all.push((name, value)); }
    Some(all)
}
pub(super) fn directive<'a>(parameters: &'a str, name: &str) -> Option<&'a str> {
    directives(parameters)?.into_iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value)
}
/// `ReplaceParameters`: put the values into `{Name}`. The braces stay, they separate the pieces later.
/// Some templates write a name in another case, or something behind it: `{Amount@money}`.
pub(super) fn fill_in(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_owned();
    for (name, value) in values {
        if !text.contains('{') { break; }
        let (whole, open, new, new_open) = (format!("{{{name}}}"), format!("{{{name}"), format!("{{{value}}}"), format!("{{{value}"));
        if text.contains(&whole) { text = text.replace(&whole, &new); }
        else if let Some(done) = replace_any_case(&text, &whole, &new).or_else(|| replace_any_case(&text, &open, &new_open)) { text = done; }
    }
    text
}
/// Replace whatever the case; `None` when it isn't there.
pub(super) fn replace_any_case(text: &str, from: &str, to: &str) -> Option<String> {
    let find = |start: usize| (start..=text.len().checked_sub(from.len())?).find(|at| text.as_bytes()[*at..*at + from.len()].eq_ignore_ascii_case(from.as_bytes()));
    if from.is_empty() { return None; }
    let mut at = find(0)?;
    let (mut out, mut last) = (String::with_capacity(text.len() + to.len()), 0);
    loop {
        out.push_str(&text[last..at]);
        out.push_str(to);
        last = at + from.len();
        match find(last) { Some(next) => at = next, None => break }
    }
    out.push_str(&text[last..]);
    Some(out)
}
/// `BuildParametersDictionary`: one value of `@item:88176?dbid:273547775?masterpiece`.
pub(super) fn value<'a>(link: &'a str, name: &str) -> Option<&'a str> {
    link.split('?').filter_map(|pair| pair.split_once(':')).find(|(key, _)| key.trim_start_matches('@').eq_ignore_ascii_case(name))
        .map(|(_, value)| value.split(':').next().unwrap_or(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn element(node: &Node) -> (String, String, String) {
        let Node::Element(e) = node else { panic!("{node:?}") };
        (e.name.to_lowercase(), node.color(), node.text())
    }
    #[test]
    fn markup_is_read_forgivingly() {
        let nodes = parse("a <3 <FONT COLOR = '#ff3300' SIZE=18>b<BR>c</font> <img src=\"img://__Icon\">d</i>");
        assert_eq!(nodes[0], Node::Text("a <3 "));
        assert_eq!(element(&nodes[1]), ("font".into(), "ff3300".into(), "b\nc".into()));
        let Node::Element(image) = &nodes[3] else { panic!() };
        assert_eq!((image.attribute("SRC"), nodes[4].text()), ("img://__Icon", "d".into()));
        let nested = parse("<font color='#1'><font>x</font>y");
        assert_eq!((nested.len(), element(&nested[0])), (1, ("font".into(), "000001".into(), "xy".into())));
        assert_eq!(parse("<font color='#ffeebe00'>x</font>")[0].color(), "eebe00");
        assert_eq!(parse("1 < 2 <font"), [Node::Text("1 < 2 <font")]);
        for broken in ["<", "</", "<a", "<a b", "<a b=", "<a b='", "<a b=''>", "<a b=>x", "<!", "<é>", "<a é='é'>é</a>é", "</a></b>"] { parse(broken); }
        assert_eq!(parse("<a b=>x")[0].text(), "x");
    }
    #[test]
    fn templates_are_filled_in() {
        let parameters = "@1\u{b}UserName\u{b}Foo\u{b}Money\u{b}50000";
        let values = directives(parameters).unwrap();
        assert_eq!(fill_in("{UserName} {username} paid {money@money} {Other}", &values), "{Foo} {username} paid {50000@money} {Other}");
        assert_eq!(fill_in("È {USERNAME}", &values), "È {Foo}");
        assert_eq!((directives("@1"), directives("@1\u{b}x").map(|v| v.len())), (None, Some(0)));
        assert_eq!(directive(parameters, "username"), Some("Foo"));
        let link = "@item:88176?dbid:273547775?masterpiece";
        assert_eq!((value(link, "item"), value(link, "DBID"), value(link, "enchantcount")), (Some("88176"), Some("273547775"), None));
    }
}
