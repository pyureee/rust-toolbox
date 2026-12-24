//! Pure FPS game-menu rendering. Typed packet/state bindings live separately.
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
pub struct View<'a> {
    pub cfg: &'a Value,
    pub misc: &'a Value,
    pub users: &'a IndexMap<String, Value>,
    pub skills: &'a IndexMap<String, IndexMap<String, Value>>,
    pub npcs: &'a [Value],
    pub abn_debug: bool,
    pub proj_debug: bool,
}
pub struct Window {
    pub rows: Vec<Value>,
    pub title: String,
}
pub fn keys(users: &IndexMap<String, Value>) -> Vec<String> {
    let mut keys: Vec<_> = users.keys().cloned().collect();
    let index = |key: &str| {
        key.parse::<u32>()
            .ok()
            .filter(|value| *value != u32::MAX && value.to_string() == key)
    };
    keys.sort_by(|a, b| match (index(a), index(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        _ => std::cmp::Ordering::Equal,
    });
    keys
}
pub fn truthy(value: &Value) -> bool {
    toolbox_plugin::settings::truthy(value)
}
pub fn number(value: &Value) -> f64 {
    toolbox_plugin::js_number::number(value)
}
pub fn string(value: &Value) -> String {
    match value {
        Value::String(v) => v.clone(),
        Value::Null => "undefined".into(),
        Value::Number(v) => toolbox_plugin::js_number::display(v.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(v) => v.to_string(),
        Value::Array(v) => v.iter().map(string).collect::<Vec<_>>().join(","),
        _ => "[object Object]".into(),
    }
}
pub fn strict(a: &Value, b: &Value) -> bool {
    if a.is_number() && b.is_number() {
        number(a) == number(b)
    } else {
        a == b
    }
}
pub fn property(object: &Value, key: &Value) -> Value {
    if key == "length" {
        if let Some(array) = object.as_array() {
            return json!(array.len());
        }
        if let Some(text) = object.as_str() {
            return json!(text.encode_utf16().count());
        }
    }
    let key = string(key);
    if let Some(array) = object.as_array() {
        return key
            .parse::<usize>()
            .ok()
            .and_then(|at| array.get(at))
            .cloned()
            .unwrap_or(Value::Null);
    }
    object.get(key).cloned().unwrap_or(Value::Null)
}
pub fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub fn index_of(value: &Value, element: &Value) -> i64 {
    array(value)
        .iter()
        .position(|value| strict(value, element))
        .map(|at| at as i64)
        .unwrap_or(-1)
}
pub fn includes(value: &Value, element: &Value) -> bool {
    index_of(value, element) >= 0
}
pub fn split(value: &Value, delimiter: &Value) -> Value {
    let text = string(value);
    let delimiter = string(delimiter);
    if delimiter.is_empty() {
        json!(text.chars().map(|c| c.to_string()).collect::<Vec<_>>())
    } else {
        json!(text.split(&delimiter).collect::<Vec<_>>())
    }
}
fn color(ctx: &View, key: &str) -> String {
    string(&ctx.misc["HexColors"][key])
}
fn row(text: String, command: Option<String>) -> Value {
    let mut row = json!({"text":text});
    if let Some(command) = command {
        row["command"] = json!(command);
    }
    row
}
pub fn skill_rows(ctx: &View, class: &str) -> Result<Vec<Value>> {
    let class_id = ctx.cfg["ClassesData"]
        .as_object()
        .context("Missing FPS class data")?
        .iter()
        .find(|(_, v)| v["name"] == class)
        .map(|(key, _)| key)
        .context("Unknown FPS skill class")?;
    let green = color(ctx, "GrnC");
    let red = color(ctx, "RedC");
    let mut rows=vec![row(format!("<font color=\"{}\" size=\"+24\"><p align=\"right\">MAIN MENU</p></font><br>",color(ctx,"PrpC")),Some("fps gui".into())),row(format!("<font color=\"{}\" size=\"+22\"><p align=\"right\">[Blacklisted skills are {}]</p></font><br>",if truthy(&ctx.cfg["HideBlacklistedSkills"]){&green}else{&red},if truthy(&ctx.cfg["HideBlacklistedSkills"]){"Hidden"}else{"Shown"}),Some(format!("fps skill blacklist;fps gui class {class}"))),row(format!("<font color=\"{}\" size=\"+19\">Click skill to blacklist it.</font><br>",color(ctx,"LBlC")),None)];
    if let Some(skills) = ctx.skills.get(class) {
        for (name, id) in skills {
            let hidden = includes(
                &ctx.cfg["ClassesData"][class_id]["CD_SkillsBlacklist"],
                &json!(string(id)),
            );
            rows.push(row(
                format!(
                    "<font color=\"{}\" size=\"+17\">[{name}]</font><br>",
                    if hidden { &green } else { &red }
                ),
                Some(format!(
                    "fps skill class {class} {};fps gui class {class}",
                    string(id)
                )),
            ));
        }
    }
    Ok(rows)
}
pub fn npc_rows(ctx: &View, kind: &str, search: &str) -> Result<Window> {
    let mut rows = vec![row(
        format!(
            "<font color=\"{}\" size=\"+24\"><p align=\"right\">MAIN MENU</p></font><br><br>",
            color(ctx, "PrpC")
        ),
        Some("fps gui".into()),
    )];
    for npc in ctx.npcs {
        let name = npc["Nm"].as_str().unwrap_or("");
        if (kind == "starts" && name.starts_with(search))
            || (kind == "search" && name.contains(search))
        {
            let hidden = array(&ctx.cfg["NpcsBlacklist"]).iter().any(|entry| {
                strict(&npc["Hz"], &entry["zone"]) && strict(&npc["Ti"], &entry["templateId"])
            });
            rows.push(row(
                format!(
                    "<font color=\"{}\" size=\"+17\">{name}</font><br>",
                    color(ctx, if hidden { "GrnC" } else { "RedC" })
                ),
                Some(format!(
                    "fps npc hide {} {};fps gui {} {search}",
                    string(&npc["Hz"]),
                    string(&npc["Ti"]),
                    if kind == "starts" { "npc" } else { "npcsearch" }
                )),
            ));
        }
    }
    Ok(Window{rows,title:format!("<font color=\"{}\">[FPS] Options - NPCs</font> | <font color=\"{}\" size=\"+16\">Search results for '{search}'</font>.",color(ctx,"LPrC"),color(ctx,"LBlC"))})
}
pub fn body(window: &Window) -> String {
    let mut body = String::new();
    for row in &window.rows {
        if body.encode_utf16().count() >= 16000 {
            body.push_str("Gui data limit exceeded, some values may be missing.");
            break;
        }
        let text = string(&row["text"]);
        if truthy(&row["command"]) {
            body.push_str(&format!(
                "<a href=\"admincommand:/@{};\">{text}</a>",
                string(&row["command"])
            ));
        } else {
            body.push_str(&text);
        }
    }
    body
}
