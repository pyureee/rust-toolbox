//! Building messages out of coloured pieces (`ChatMessage`, `SystemMessage`, `MessagePieceBuilder`, `SystemMessageParser`).
use super::{markup::{self, Node}, model::*, Sender};
use crate::{db::{Db, SystemMessageData}, enums::*, game, Tcc};

const HEROIC: &str = "F28730";
const GOLD: &str = "FFB033";
const URL: &str = "7289DA";
/// `TccUtils.GradeToColorString`.
pub fn grade_color(grade: RareGrade) -> &'static str {
    match grade { RareGrade::Common => "FFFFFF", RareGrade::Uncommon => "4DCB30", RareGrade::Rare => "009ED9", RareGrade::Superior => "EEBE00", RareGrade::Heroic => HEROIC }
}
/// An item's name in the colour of its grade; `None` when it is not in the table.
pub(super) fn item(db: &Db, id: u32) -> Option<Piece> {
    db.item(id).map(|item| Piece { text: format!("<{}>", item.name), color: grade_color(item.grade).into(), ..Piece::default() })
}

/// A message being put together.
struct Builder<'a> { t: &'a Tcc, message: ChatMessage, /** The next piece begins a line. */ new_line: bool }
impl Builder<'_> {
    /// Add a piece. A line break inside it begins a new one.
    fn add(&mut self, kind: PieceKind, text: &str, color: &str) {
        for (index, line) in text.split('\n').enumerate() {
            self.new_line |= index > 0;
            let line = if index > 0 { line.trim_start_matches('\t') } else { line }.trim_end_matches('\r');
            if line.is_empty() { continue; }
            let new_line = std::mem::take(&mut self.new_line) && !self.message.pieces.is_empty();
            if new_line { self.message.plain.push('\n'); }
            if !matches!(kind, PieceKind::Icon(_)) { self.message.plain.push_str(line); }
            self.message.pieces.push(Piece { kind: kind.clone(), text: line.into(), color: color.into(), size: None, new_line });
        }
    }
    fn text(&mut self, text: &str, color: &str) { self.add(PieceKind::Text, text, color); }

    // ---- what players write
    fn node(&mut self, node: &Node) {
        let color = match node.color() { color if color.eq_ignore_ascii_case("F93ECE") => HEROIC.into(), color => color };
        let (attributes, children) = match node { Node::Element(e) => (!e.attributes.is_empty(), &e.children[..]), Node::Text(_) => (false, &[][..]) };
        match children {
            [Node::Element(link)] if attributes && link.name.to_ascii_lowercase().contains("chatlinkaction") => self.link(link.attribute("param"), &children[0].text(), &color),
            [inner @ Node::Element(_)] if attributes => self.node(inner),
            _ => {
                let text = node.text();
                self.message.contains_player_name |= game::is_mention(self.t, &text);
                // Trading in the global channel is shown as what it is.
                if self.message.channel == ChatChannel::Global && is_trade(&text) { self.message.channel = ChatChannel::TradeRedirect; }
                let color = if !attributes && self.message.channel == ChatChannel::ReceivedWhisper { GOLD } else { &color };
                self.words(&text, color);
            }
        }
    }
    /// `GetPieceContent`: web addresses become pieces to click.
    fn words(&mut self, text: &str, color: &str) {
        let mut plain = String::new();
        for word in text.split_inclusive(' ') {
            let Some(url) = url(word) else { plain.push_str(word); continue };
            // As in the original, what stands before an address has the channel's colour.
            self.text(&markup::unescape(&std::mem::take(&mut plain)), "");
            self.add(PieceKind::Url(url), &markup::unescape(word), URL);
        }
        self.text(&markup::unescape(&plain), color);
    }
    /// `ParseChatLinkAction`: something to click that the game knows.
    fn link(&mut self, link: &str, text: &str, color: &str) {
        let place = if link.starts_with('3') { place(&self.t.db, link) } else { None };
        let kind = if link.starts_with(['1', '2', '3', '7']) { PieceKind::Link(link.into()) } else { PieceKind::Text };
        self.add(kind, &place.unwrap_or_else(|| markup::unescape(text)), color);
    }

    // ---- what the game says
    fn system_node(&mut self, node: &Node, values: &[(&str, &str)]) {
        if self.icon(node) { return; }
        let color = node.color();
        let content = markup::fill_in(&node.text(), values);
        // `{@select:{count}/s//s}`: 1 = the count is next, 2 = the ending is next.
        let (mut step, mut plural) = (0, false);
        for part in content.split(['{', '}']).filter(|part| !part.is_empty()) {
            match step {
                1 => { plural = part.trim() != "1"; step = 2; continue; }
                2 => {
                    if part == "/s//s" && plural {
                        if let Some(last) = self.message.pieces.last_mut() { last.text.push('s'); self.message.plain.push('s'); }
                    }
                    (step, plural) = (0, false);
                    continue;
                }
                _ if starts_with(part, "@select") => { step = 1; continue; }
                _ => self.system_part(part, &color),
            }
        }
    }
    fn icon(&mut self, node: &Node) -> bool {
        let Node::Element(image) = node else { return false };
        if !image.is("img") { return false; }
        let name = image.attribute("src").replace("img://__", "").to_lowercase();
        self.add(PieceKind::Icon(name.clone()), &name, "");
        true
    }
    fn system_part(&mut self, part: &str, color: &str) {
        let db = self.t.db.clone();
        if !part.contains('@') { return self.text(&markup::unescape(part), color); }
        let id = |name: &str| markup::value(part, name).and_then(|value| value.trim().parse::<u32>().ok());
        let named = |name: &str, known: &dyn Fn(u32) -> Option<String>| {
            let id = id(name);
            id.and_then(known).or_else(|| id.map(|id| id.to_string())).unwrap_or_else(|| part.into())
        };
        // The longer names come before the ones they contain.
        const KINDS: [&str; 13] = ["@item", "@abnormal", "@guildquest", "@dungeon", "@accountbenefit", "@achievementgradeinfo", "@achievement", "@quest",
            "@creature", "@rgn", "@zonename", "@money", ""];
        let lower = part.to_ascii_lowercase();
        let text = match KINDS.into_iter().find(|kind| lower.contains(kind)).unwrap_or("") {
            "@item" => return self.system_item(part),
            "@abnormal" => part.split(':').nth(1).and_then(|id| id.trim().parse().ok()).and_then(|id| db.abnormality(id)).map_or_else(|| "Unknown".into(), |a| a.name.clone()),
            "@guildquest" => named("guildquest", &|id| db.guild_quests.get(&id).cloned()),
            "@dungeon" => named("dungeon", &|id| db.dungeon(id).map(|d| d.name.clone())),
            "@accountbenefit" => named("accountbenefit", &|id| db.benefits.get(&id).cloned()),
            "@achievementgradeinfo" => {
                let color = match id("achievementgradeinfo") { Some(104) => "38BDE5", Some(105) => "FF264B", _ => "FCB06F" };
                return self.text(&named("achievementgradeinfo", &|id| db.achievement_grades.get(&id).cloned()), color);
            }
            "@achievement" => named("achievement", &|id| db.achievement_name(id).map(|name| format!("[{name}]"))),
            "@quest" => named("quest", &|id| db.quests.get(&id).cloned()),
            "@creature" => creature(&db, part).unwrap_or_else(|| markup::value(part, "creature").unwrap_or(part).into()),
            "@rgn" => named("rgn", &|id| Some(db.region_name(id))),
            "@zonename" => named("zonename", &|id| Some(db.zone_name(id))),
            "@money" => {
                let copper = part.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
                self.message.channel = ChatChannel::Money;
                let money = Money::new(copper);
                return self.add(PieceKind::Money(money), &money.to_string(), color);
            }
            _ => markup::unescape(part),
        };
        self.text(&text, color);
    }
    /// `BuildSysMsgItem`: with its enchantment, and clickable.
    fn system_item(&mut self, part: &str) {
        let number = |name: &str| markup::value(part, name).and_then(|value| value.trim().parse::<i64>().ok()).unwrap_or(0);
        let (id, uid) = (number("item") as u32, number("dbid"));
        let link = if uid != 0 { format!("1#####{id}@{uid}") } else { format!("1#####{id}") };
        let enchant = markup::value(part, "enchantcount").map_or_else(String::new, |count| format!("+{count} "));
        let (name, grade) = self.t.db.item(id).map_or_else(|| (format!("Unknown item [{id}]"), RareGrade::Common), |item| (item.name.clone(), item.grade));
        self.add(PieceKind::Link(link), &format!("<{enchant}{name}>"), grade_color(grade));
    }

    /// `SplitSimplePieces`, the part about trading: `15k` becomes 15 000 gold.
    fn finish(mut self) -> ChatMessage {
        if !matches!(self.message.channel, ChatChannel::Trade | ChatChannel::TradeRedirect) { return self.message; }
        for piece in std::mem::take(&mut self.message.pieces) {
            if piece.kind != PieceKind::Text || !piece.text.split(' ').any(|word| gold(word).is_some()) { self.message.pieces.push(piece); continue; }
            let mut new_line = piece.new_line;
            let mut push = |kind, text: &str| self.message.pieces.push(Piece { kind, text: text.into(), new_line: std::mem::take(&mut new_line), ..piece.clone() });
            let mut plain = String::new();
            for word in piece.text.split_inclusive(' ') {
                let Some(gold) = gold(word) else { plain.push_str(word); continue };
                if !plain.is_empty() { push(PieceKind::Text, &std::mem::take(&mut plain)); }
                let money = Money { gold, silver: 0, copper: 0 };
                push(PieceKind::Money(money), &money.to_string());
            }
            if !plain.is_empty() { push(PieceKind::Text, &plain); }
        }
        self.message
    }
}
fn starts_with(text: &str, start: &str) -> bool { text.get(..start.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(start)) }
pub(super) fn is_trade(text: &str) -> bool { let text = text.to_ascii_lowercase(); ["wts", "wtb", "wtt"].iter().any(|word| text.contains(word)) }
/// `100g` or `15k`, the way traders write gold.
fn gold(word: &str) -> Option<i64> {
    let word = word.trim_end();
    let (thousands, number) = match word.bytes().last()? { b'k' | b'K' => (1000, &word[..word.len() - 1]), b'g' | b'G' => (1, &word[..word.len() - 1]), _ => return None };
    number.parse::<i32>().ok().map(|number| number as i64 * thousands)
}
/// The address to open when a word is one.
fn url(word: &str) -> Option<String> {
    let word = word.trim_end();
    if starts_with(word, "discord.gg") || starts_with(word, "twitch.tv") { return Some(format!("https://{}", markup::unescape(word))); }
    let host = ["https://", "http://"].iter().find(|scheme| starts_with(word, scheme)).map(|scheme| &word[scheme.len()..])?;
    (host.starts_with(char::is_alphanumeric) && host.contains('.')).then(|| markup::unescape(word))
}
/// `3#####1_2_9@7001@x,y,z`: a point on the map, by the names of its region and section (`ParseHtmlLocation`).
fn place(db: &Db, link: &str) -> Option<String> {
    let mut numbers = link.get(6..)?.split('@').next()?.split('_').map(|n| n.trim().parse::<u32>().ok());
    let (world, guard, section) = (numbers.next()??, numbers.next()??, numbers.next()??);
    let section = if (world, guard, section) == (1, 2, 9) { 7 } else { section };
    let section = db.region_name(db.section(world, guard, section)?.name_id);
    let guard = match db.worlds.get(&world)?.guards.get(&guard)?.name_id { 0 => String::new(), name => db.region_name(name) };
    Some(if guard.is_empty() || guard == section { format!("<{section}>") } else { format!("<{guard} - {section}>") })
}
/// `@creature:26#5001`: zone and number.
pub(super) fn creature(db: &Db, link: &str) -> Option<String> {
    let (zone, template) = markup::value(link, "creature")?.split_once('#')?;
    db.shown_monster(template.trim().parse().ok()?, zone.trim().parse().ok()?).map(|monster| monster.name.clone())
}

/// A message from a player or from TCC itself.
pub(super) fn player_message(t: &Tcc, id: u64, channel: ChatChannel, author: &str, raw: &str, sender: Sender) -> ChatMessage {
    let author = if author.contains('<') { markup::parse(author).iter().map(Node::text).collect() } else { author.to_owned() };
    let server = Some(sender.server_id).filter(|id| *id != 0 && *id != t.game.me.server_id);
    let shown_author = server.map_or_else(|| author.clone(), |id| match t.db.server(id) {
        Some(server) => format!("{author}@({})-{}", server.region, server.name),
        None => format!("{author}@{id}"),
    });
    let leads = channel == ChatChannel::Raid && t.game.group.leader.as_ref().is_some_and(|leader| leader.name == author);
    let mut builder = Builder { t, message: ChatMessage { id, channel: if leads { ChatChannel::RaidLeader } else { channel }, time: t.now, raw: raw.into(), shown_author, author,
        author_game_id: sender.game_id, author_player_id: sender.player_id, author_server_id: sender.server_id, is_gm: sender.gm, ..ChatMessage::default() }, new_line: false };
    match channel {
        ChatChannel::Greet | ChatChannel::Angler => builder.text(&markup::unescape(raw), ""),
        ChatChannel::Emote => {
            let social = raw.split_once("@social:").and_then(|(_, id)| t.db.social.get(&id.trim().parse().ok()?));
            let text = social.map_or_else(|| format!("{} {raw}", builder.message.author), |text| text.replace("{Name}", &builder.message.author));
            builder.text(&text, "");
        }
        _ => for node in markup::parse(raw) { builder.node(&node); },
    }
    builder.finish()
}
/// A message of the game: its template with the values of `parameters` filled in.
pub(super) fn system_message(t: &Tcc, id: u64, parameters: &str, template: &SystemMessageData, channel: ChatChannel, author: &str) -> ChatMessage {
    let mut builder = Builder { t, message: ChatMessage { id, channel, time: t.now, raw: parameters.into(), author: author.into(), shown_author: author.into(), ..ChatMessage::default() }, new_line: false };
    let source = markup::unescape(&template.template);
    let nodes = markup::parse(&source);
    match markup::directives(parameters) {
        Some(values) => for node in &nodes { builder.system_node(node, &values); },
        None => {
            for node in &nodes { if !builder.icon(node) { builder.text(&node.text(), &node.color()); } }
            builder.message.raw = nodes.last().map(Node::text).unwrap_or_default();
        }
    }
    builder.finish()
}
