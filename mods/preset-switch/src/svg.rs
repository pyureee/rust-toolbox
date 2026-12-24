//! The player's own SVG icons. Only shapes, colors and links inside the picture itself are kept.
use super::{icons, transfer};
use regex::Regex;
use std::{collections::HashSet, sync::OnceLock};

pub(super) const MOST_ICONS: usize = 60;
const MOST_BYTES: usize = 150 * 1024;
const MOST_SHAPES: usize = 4000;
const TAGS: [&str; 19] = [
    "svg", "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon", "defs", "lineargradient",
    "radialgradient", "stop", "clippath", "mask", "use", "text", "tspan", "title",
];
const ATTRIBUTES: [&str; 62] = [
    "d", "cx", "cy", "r", "rx", "ry", "x", "y", "x1", "y1", "x2", "y2", "dx", "dy", "width", "height", "points",
    "transform", "fill", "fill-opacity", "fill-rule", "clip-rule", "stroke", "stroke-width", "stroke-linecap",
    "stroke-linejoin", "stroke-opacity", "stroke-dasharray", "stroke-dashoffset", "stroke-miterlimit", "opacity", "id",
    "offset", "stop-color", "stop-opacity", "gradientunits", "gradienttransform", "spreadmethod", "fx", "fy", "fr",
    "clip-path", "clippathunits", "mask", "maskunits", "viewbox", "preserveaspectratio", "href", "font-size",
    "font-weight", "font-family", "text-anchor", "dominant-baseline", "letter-spacing", "style", "display",
    "visibility", "vector-effect", "paint-order", "color", "xlink:href", "class",
];
const STYLES: [&str; 19] = [
    "fill", "fill-opacity", "fill-rule", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-opacity",
    "stroke-dasharray", "stroke-miterlimit", "opacity", "stop-color", "stop-opacity", "clip-rule", "display", "font-size",
    "font-weight", "font-family", "text-anchor",
];
macro_rules! pattern {
    ($text:expr) => {{
        static PATTERN: OnceLock<Regex> = OnceLock::new();
        PATTERN.get_or_init(|| Regex::new($text).expect("Compiled pattern"))
    }};
}

/// The name of an icon in the settings: it follows from the picture.
pub(super) fn id(svg: &str) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, svg.as_bytes());
    let hex: String = hash.as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
    format!("c-{}", &hex[..10])
}
pub(super) fn name(name: &str, otherwise: &str) -> String {
    let name: String = pattern!(r"(?i)\.svg$").replace(name, "").chars()
        .filter(|letter| !"<>\"'&".contains(*letter)).take(32).collect();
    if name.is_empty() { otherwise.into() } else { name }
}
/// Whether a saved picture holds nothing that runs or loads something.
pub(super) fn is_safe(svg: &str) -> bool {
    let bad = pattern!(
        r#"(?i)<script|<foreignObject|<iframe|<embed|<object|<image|<audio|<video|<animate|<set\b|<!ENTITY|<!DOCTYPE|<\?|\son[a-z]+\s*=|javascript:|data:|@import|(?:xlink:)?href\s*=\s*["'](?:[^#]|$)|url\((?:[^#]|$)"#
    );
    (21..=MOST_BYTES).contains(&svg.len())
        && pattern!(r"^<svg[\s>]").is_match(svg)
        && svg.ends_with("</svg>")
        && !bad.is_match(svg)
}

fn safe_value(name: &str, value: &str) -> bool {
    if pattern!(r"(?i)javascript:|data:|expression\(|@import|<|>").is_match(value) {
        return false;
    }
    if name == "href" {
        return pattern!(r"^#[\w-]+$").is_match(value);
    }
    !pattern!(r"(?i)url\(").is_match(value) || pattern!(r#"(?i)^\s*url\(\s*['"]?#[\w-]+['"]?\s*\)\s*$"#).is_match(value)
}
fn clean_style(style: &str) -> String {
    let kept: Vec<_> = style
        .split(';')
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_lowercase(), value.trim()))
        .filter(|(name, value)| STYLES.contains(&name.as_str()) && safe_value(name, value))
        .map(|(name, value)| format!("{name}:{value}"))
        .collect();
    kept.join(";")
}
fn escape(text: &str, into: &mut String) {
    for letter in text.chars() {
        match letter {
            '&' => into.push_str("&amp;"),
            '<' => into.push_str("&lt;"),
            '>' => into.push_str("&gt;"),
            '"' => into.push_str("&quot;"),
            _ => into.push(letter),
        }
    }
}
struct Cleaner {
    out: String,
    shapes: usize,
    colors: HashSet<String>,
    tint: bool,
}
impl Cleaner {
    fn children(&mut self, of: roxmltree::Node, depth: usize) -> Result<(), &'static str> {
        if depth > 100 {
            return Err("Слишком сложный файл (больше 4000 элементов).");
        }
        for child in of.children() {
            if child.is_text() {
                if of.tag_name().name().to_lowercase() != "svg" {
                    escape(child.text().unwrap_or(""), &mut self.out);
                }
                continue;
            }
            if !child.is_element() {
                continue;
            }
            let tag = child.tag_name().name();
            let lower = tag.to_lowercase();
            if lower == "svg" || !TAGS.contains(&lower.as_str()) {
                // Shapes in a link or an inner picture are kept without it.
                if ["svg", "a", "switch"].contains(&lower.as_str()) {
                    self.children(child, depth + 1)?;
                }
                continue;
            }
            self.shapes += 1;
            if self.shapes > MOST_SHAPES {
                return Err("Слишком сложный файл (больше 4000 элементов).");
            }
            if lower == "title" {
                continue;
            }
            self.out += &format!("<{tag}");
            for attribute in child.attributes() {
                let name = attribute.name();
                self.attribute(&lower, name, attribute.value());
            }
            if self.tint && lower == "stop" && child.attribute("stop-color").is_none() {
                self.out += " stop-color=\"currentColor\"";
            }
            self.out.push('>');
            self.children(child, depth + 1)?;
            self.out += &format!("</{tag}>");
        }
        Ok(())
    }
    fn attribute(&mut self, tag: &str, name: &str, value: &str) {
        let lower = name.to_lowercase();
        if !ATTRIBUTES.contains(&lower.as_str()) || ["class", "color"].contains(&lower.as_str()) {
            return;
        }
        let mut value = if lower == "style" { clean_style(value) } else { value.to_owned() };
        if value.is_empty() || lower != "style" && !safe_value(&lower, &value) {
            return;
        }
        let paint = ["fill", "stroke", "stop-color"].contains(&lower.as_str());
        if paint && !pattern!(r"(?i)^(none|currentColor|url\(|transparent|inherit)").is_match(&value) {
            self.colors.insert(value.to_lowercase());
        }
        if self.tint {
            if paint && (tag == "stop" || !pattern!(r"(?i)^(none|url\()").is_match(&value)) {
                value = "currentColor".into();
            } else if lower == "style" {
                value = value
                    .split(';')
                    .map(|line| match line.split_once(':') {
                        Some((name @ ("fill" | "stroke"), color)) if !pattern!(r"(?i)^(none|url\()").is_match(color) => {
                            format!("{name}:currentColor")
                        }
                        _ => line.to_owned(),
                    })
                    .collect::<Vec<_>>()
                    .join(";");
            }
        }
        self.out += &format!(" {name}=\"");
        escape(&value, &mut self.out);
        self.out.push('"');
    }
}
/// The part of the picture to show, and its shapes.
struct Clean {
    view: String,
    shapes: String,
    colors: usize,
}
fn clean(text: &str, tint: bool) -> Result<Clean, &'static str> {
    if text.trim().is_empty() {
        return Err("Пустой файл.");
    }
    if text.len() > MOST_BYTES {
        return Err("Файл больше 150 КБ — упростите иконку.");
    }
    let broken = "Это не SVG-файл или он повреждён.";
    let text = pattern!(r"(?i)<!DOCTYPE[^>]*>").replace(text.trim_start_matches('\u{feff}'), "");
    let document = roxmltree::Document::parse(&text).map_err(|_| broken)?;
    let root = document.root_element();
    if root.tag_name().name().to_lowercase() != "svg" {
        return Err(broken);
    }
    let side = |name: &str| {
        let value = root.attribute(name)?;
        let digits = value.find(|letter: char| !letter.is_ascii_digit() && letter != '.').unwrap_or(value.len());
        value[..digits].parse::<f64>().ok().filter(|side| *side > 0.)
    };
    let view = match root.attribute("viewBox") {
        Some(view) if !view.is_empty() => view.to_owned(),
        _ => side("width").zip(side("height")).map_or("0 0 24 24".into(), |(width, height)| format!("0 0 {width} {height}")),
    };
    let numbers = pattern!(r"^[\d.\s,eE+-]+$").is_match(&view);
    let mut cleaner = Cleaner { out: String::new(), shapes: 0, colors: HashSet::new(), tint };
    cleaner.children(root, 0)?;
    if cleaner.shapes == 0 {
        return Err("В файле нет фигур.");
    }
    Ok(Clean {
        view: if numbers { view.trim().to_owned() } else { "0 0 24 24".into() },
        shapes: cleaner.out,
        colors: cleaner.colors.len(),
    })
}
/// The picture to save, and whether it has one color and so may follow the preset's. The error is a
/// text for `Language::text`.
pub fn sanitize(text: &str) -> Result<(String, bool), &'static str> {
    let picture = clean(text, false)?;
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{}\">{}</svg>", picture.view, picture.shapes);
    if svg.len() > MOST_BYTES {
        return Err("Файл больше 150 КБ — упростите иконку.");
    }
    Ok((svg, picture.colors <= 1))
}

/// A whole picture of one of the mod's icons in this color.
fn built_in(id: &str, color: &str) -> Option<String> {
    let (_, _, shapes) = icons::GROUPS.iter().flat_map(|(_, icons)| *icons).find(|(name, ..)| *name == id)?;
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" color=\"{color}\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{shapes}</svg>"
    ))
}
/// The picture of a preset's icon, or the star if there is none by this name. `custom` is the
/// `customIcons` in the settings.
pub fn picture(id: &str, custom: &serde_json::Value, color: &str) -> String {
    let color = if transfer::is_color(color) && !color.is_empty() { color } else { "#4fb3ff" };
    if let Some(picture) = built_in(id, color) {
        return picture;
    }
    let own = custom.get(id).and_then(|icon| {
        let tint = toolbox_plugin::settings::truthy(&icon["tint"]);
        let picture = clean(icon["svg"].as_str()?, tint).ok()?;
        let fill = if tint { "currentColor" } else { "#000" };
        Some(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{}\" color=\"{color}\" fill=\"{fill}\" stroke=\"none\">{}</svg>",
            picture.view, picture.shapes
        ))
    });
    own.unwrap_or_else(|| built_in("star", color).unwrap_or_default())
}
/// The color a preset's icon has if nobody chose one.
pub fn default_color(id: &str) -> &'static str {
    icons::DEFAULT_COLORS.iter().find(|(name, _)| *name == id).map_or("", |(_, color)| color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_shapes_and_colors_are_left_of_a_file() {
        let (svg, one_color) = sanitize(
            r##"<?xml version="1.0"?><!DOCTYPE svg PUBLIC "x" "y"><svg width="32px" height="16" onload="x()" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
            <script>alert(1)</script><title>T</title><a href="https://example.com"><path d="M0 0" fill="#F00" onclick="x()" style="fill:#f00;background:url(x);stroke:url(http://x)"/></a>
            <image href="x.png"/><use xlink:href="#a"/><use xlink:href="file:///c:/x"/><g fill="url(#b)"><rect width="1" fill="url(http://x)"/></g></svg>"##,
        )
        .unwrap();
        assert_eq!(svg, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 16"><path d="M0 0" fill="#F00" style="fill:#f00"></path><use href="#a"></use><use></use><g fill="url(#b)"><rect width="1"></rect></g></svg>"##);
        assert!(one_color && is_safe(&svg));
        for (text, error) in [
            ("", "Пустой файл."), ("<html/>", "Это не SVG-файл или он повреждён."), ("<svg", "Это не SVG-файл или он повреждён."),
            ("<svg xmlns=\"http://www.w3.org/2000/svg\"/>", "В файле нет фигур."),
        ] {
            assert_eq!(sanitize(text).unwrap_err(), error, "{text}");
        }
        assert_eq!(sanitize(&" ".repeat(MOST_BYTES).replace(' ', "x")).unwrap_err(), "Это не SVG-файл или он повреждён.");
        assert!(sanitize(&"x".repeat(MOST_BYTES + 1)).unwrap_err().starts_with("Файл больше"));
    }
    #[test]
    fn saved_pictures_that_load_or_run_something_are_refused() {
        for inside in ["<script/>", "<path onload=\"x\"/>", "<use href=\"http://x\"/>", "<path fill=\"url(http://x)\"/>", "<image/>"] {
            assert!(!is_safe(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{inside}</svg>")), "{inside}");
        }
        assert!(is_safe("<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"#x\"/></svg>"));
        assert!(!is_safe("<svg></svg>"));
    }
    #[test]
    fn an_icon_takes_the_color_of_its_preset() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 9 9\"><path fill=\"#123456\" d=\"M0 0\"/></svg>";
        let custom = |tint: bool| json!({"c-1":{"name":"x","svg":svg,"tint":tint}});
        assert!(picture("c-1", &custom(true), "#ff0000").contains("color=\"#ff0000\" fill=\"currentColor\" stroke=\"none\"><path fill=\"currentColor\""));
        assert!(picture("c-1", &custom(false), "#ff0000").contains("<path fill=\"#123456\""));
        assert_eq!(picture("gone", &custom(true), "#ff0000"), picture("star", &json!(null), "#ff0000"));
        assert_eq!((default_color("shield"), default_color("star")), ("#5aa9ff", ""));
        assert_eq!(id("abc"), "c-a9993e3647");
        assert_eq!(name("My <b>.SVG", "x"), "My b");
    }
}
