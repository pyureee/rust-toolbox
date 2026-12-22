//! Writing the two tables the player can change.
use super::*;
use anyhow::Result;
use std::fmt::Write;

fn escaped(text: &str) -> String { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }
/// `bool.ToString()`.
fn named(value: bool) -> &'static str { if value { "True" } else { "False" } }

impl Db {
    /// The dungeons shown in the dashboard, in the player's own file (`SaveCustomDefs`).
    pub fn save_dungeons(&self) -> Result<()> {
        if self.folder.as_os_str().is_empty() { return Ok(()); }
        let mut text = String::new();
        for d in self.dungeons.values().filter(|d| d.index != -1 && d.show) {
            let short_name = d.short_name.replace(['\t', '\r', '\n'], " ");
            writeln!(text, "{}\t{}\t{}\t{}\t{}\t{}\t{}", d.id, short_name, d.max_base_runs, d.item_level, named(d.doubles_on_elite), d.index, d.reset_mode.name())?;
        }
        crate::files::write(&self.folder.join(update::DUNGEON_LIST), text.as_bytes())
    }
    /// Which monsters count as bosses and which are hidden (`monsters-override.xml`).
    pub fn save_overrides(&self) -> Result<()> {
        if self.folder.as_os_str().is_empty() { return Ok(()); }
        let mut text = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Zones>\n");
        let mut open = None;
        for (&(zone, template), entry) in &self.overrides {
            if open != Some(zone) {
                if open.is_some() { text += "  </Zone>\n"; }
                writeln!(text, "  <Zone id=\"{zone}\">")?;
                open = Some(zone);
            }
            write!(text, "    <Monster id=\"{template}\"")?;
            for (name, value) in [("isBoss", entry.is_boss), ("isHidden", entry.is_hidden)] {
                if let Some(value) = value { write!(text, " {name}=\"{}\"", named(value))?; }
            }
            for (name, value) in &entry.other { write!(text, " {name}=\"{}\"", escaped(value))?; }
            text += " />\n";
        }
        if open.is_some() { text += "  </Zone>\n"; }
        text += "</Zones>\n";
        crate::files::write(&self.folder.join(update::MONSTER_OVERRIDE), text.as_bytes())
    }
}
