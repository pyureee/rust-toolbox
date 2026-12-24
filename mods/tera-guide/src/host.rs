//! Native interfaces used by the compiled guide code: packets, owned timers,
//! Library data, settings, geometry and text. Unsupported calls fail explicitly.
use super::{
    core::Task,
    runtime::{Context, Heap, Host, V},
};
use anyhow::{bail, Context as _, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::sync::Arc;
impl Context {
    pub fn host_get(&mut self, host: &mut Host<'_>, path: &str, key: &str) -> Result<V> {
        let alias = match (path, key) {
            ("dispatch", "_mod") => Some("mod"),
            ("dispatch", "require") | ("mod", "require") => Some("requires"),
            ("requires", "library") => Some("library"),
            ("library", "player") => Some("player"),
            ("library", "entity") => Some("entity"),
            ("library", "effect") => Some("effect"),
            ("library", "library") => Some("geometry"),
            ("mod", "dispatch") => Some("wire"),
            ("mod", "game") => Some("game"),
            ("game", "me") => Some("me"),
            ("deps", "mod") => Some("mod"),
            ("deps", "zone") => Some("zone"),
            ("deps", "handlers") => Some("handlers"),
            ("deps", "lang") => Some("lang"),
            ("deps", "proto") => Some("proto"),
            ("deps", "speech") => Some("speech"),
            ("handlers", "types") => Some("handlers"),
            ("zone", "guide") => Some("guide"),
            ("module.parent", "exports") => Some("parent_exports"),
            ("parent_exports", "spawn") => Some("SpawnModule"),
            ("SpawnModule", "Spawn") => Some("Spawn"),
            ("player", "playersInParty") => Some("party"),
            ("events", "EventEmitter") => Some("EventEmitter"),
            _ => None,
        };
        if let Some(alias) = alias {
            return Ok(V::host(alias));
        }
        if path == "deps" && self.core.classes.contains_key(key) {
            return Ok(self.core.classes[key].clone());
        }
        match(path,key){
            ("global",key)=>return Ok(self.variable(self.global,key)),
            ("mod","settings")=>return Ok(self.core.settings.clone()),
            ("mod","majorPatchVersion")=>return Ok(V::Num(host.patch as f64)),
            ("mod","minorPatchVersion")=>return Ok(V::Num(host.dispatch.minor_patch_version() as f64)),
            ("mod","protocolVersion")|("wire","protocolVersion")|("dispatch","protocolVersion")=>return Ok(V::Num(host.protocol as f64)),
            ("mod","serverId")=>return Ok(V::Num(1.)),
            ("mod","serverList")|("mod.connection.metadata","serverList")=>return Ok(self.from_json(&json!({"1":{"name":host.server_name}}))),
            ("mod","info")=>return Ok(self.from_json(&json!({"name":"tera-guide","path":"modules/tera-guide"}))),
            ("deps","params")=>return Ok(self.from_json(&json!({"languages":["en","ru"],"command":["guide"],"chat_name":"Guide","colors":{"gui":{},"general":{}}}))),
            ("guide","id")|("zone","id")=>return Ok(V::text(&self.core.zone)),
            ("guide","type")=>return Ok(V::Num(self.core.skill_type as f64)),
            ("guide","context")=>return Ok(self.rules.clone()),
            ("guide","data")=>return Ok(self.core.guide_data.clone()),
            ("guide","settings")|("zone","settings")=>{let dungeons=self.own(&self.core.settings,"dungeons");let row=self.own(&dungeons,&self.core.zone);if !row.undefined(){return Ok(row);}return Ok(self.from_json(&json!({"verbose":true,"spawnObject":true})));},
            ("zone","loaded")=>return Ok(V::Bool(self.core.loaded)),
            ("guide","hooks")=>return Ok(V::host("guide_hooks")),
            ("guide_hooks","list")=>return Ok(V::host("guide_hooks_list")),
            ("guide_hooks_list","size")=>return Ok(V::Num(self.core.hook_names.len()as f64)),
            ("handlers","data")=>return Ok(self.core.handler_data.clone()),
            ("handlers","send")=>return Ok(self.core.classes["send"].clone()),
            ("lang","language")=>return Ok(V::text(&self.core.language)),
            ("lang","languageUC")=>return Ok(V::text(self.core.language.to_uppercase())),
            ("lang","defaultLanguage")=>return Ok(V::text("en")),
            ("lang","systemLanguage")=>return Ok(V::text(super::system_culture().split('-').next().unwrap_or("en"))),
            ("lang","systemCulture")=>return Ok(V::text(super::system_culture())),
            ("lang","strings")=>{let data=super::data();let strings=data["languages"].get(&self.core.language).unwrap_or(&data["languages"]["en"]);return Ok(self.from_json(strings));},
            ("speech","selectedVoices")=>{let voices=host.engine.upgrade().map(|e|e.speech.voices(&self.core.language)).unwrap_or(json!({"male":false,"female":false}));return Ok(self.from_json(&voices));},
            ("Math","PI")=>return Ok(V::Num(std::f64::consts::PI)),
            ("SpawnModule",key)=>if let Some(value)=super::data()["spawn"].get(key){return Ok(self.from_json(value));},
            ("player",key)=>{
                if matches!(key, "loc" | "pos") {
                    return Ok(self.from_json(&host.library.player_loc_json()));
                }
                if key == "moving" {
                    return Ok(V::Bool(host.library.moving()));
                }
                let player=host.library.player_shared();if let Some(value)=player.get(key){return Ok(if key=="gameId"{V::Big(value.as_u64().or_else(||value.as_str()?.parse().ok()).unwrap_or(0)as i128)}else{self.from_json(value)});}
            },
            ("me","inDungeon")=>return Ok(V::Bool(host.model.me.in_dungeon())),
            ("me",key)=>{let me=host.model.me.snapshot();if let Some(value)=me.get(key){return Ok(self.from_json(value));}},
            ("entity",key) if ["mobs","npcs","players","unknown"].contains(&key)=>return Ok(V::host(format!("entities.{key}"))),
            _=>{}
        }
        if let Some(group) = path.strip_prefix("entities.") {
            if let Ok(id) = key.parse::<u64>() {
                if let Some(value) = host.library.in_group(group, id).then(|| host.library.entity_data(id)).flatten() {
                    return Ok(self.from_json(&value));
                }
                return Ok(V::Undefined);
            }
        }
        Ok(V::host(format!("{path}.{key}")))
    }
    pub fn host_set(&mut self, path: &str, key: &str, value: V) -> Result<()> {
        match (path, key) {
            ("global", key) => self.declare(self.global, key, value),
            ("guide", "type") => self.core.skill_type = value.integer() as u8,
            ("guide.data", "ent") => self.last_entity = value,
            _ => bail!("Unsupported native guide property assignment {path}.{key}"),
        };
        Ok(())
    }
    pub fn host_method(
        &mut self,
        host: &mut Host<'_>,
        receiver: V,
        name: &str,
        args: Vec<V>,
        env: usize,
    ) -> Result<V> {
        if self.own(&receiver, "__spawn").truthy() {
            self.shape(host, receiver, name, args)?;
            return Ok(V::Undefined);
        }
        if let V::Host(path) = receiver {
            return self.host_call(host, &format!("{path}.{name}"), args, env);
        }
        bail!("Unsupported compiled guide method {name}")
    }
    pub fn host_call(
        &mut self,
        host: &mut Host<'_>,
        path: &str,
        args: Vec<V>,
        env: usize,
    ) -> Result<V> {
        let a = args.first().cloned().unwrap_or(V::Undefined);
        let b = args.get(1).cloned().unwrap_or(V::Undefined);
        if let Some(handler) = path.strip_prefix("handlers.") {
            return match handler {
                "trigger" => {
                    self.trigger_action(host, a, b, args.get(2).cloned().unwrap_or(V::Null))
                }
                "delay" => {
                    let delay = b.number();
                    if delay.is_finite() && delay > 0. {
                        Ok(V::Num(self.schedule_task(
                            host,
                            delay as u64,
                            Task::Call(a, args.into_iter().skip(2).collect()),
                        )? as f64))
                    } else {
                        self.call(host, a, args.into_iter().skip(2).collect(), env)?;
                        Ok(V::Bool(false))
                    }
                }
                name => {
                    let entity = if b.undefined() { V::Null } else { b };
                    let key = args.get(2).cloned().unwrap_or(V::Null);
                    if a.undefined() || matches!(self.node(&a), Some(Heap::Array(_))) {
                        self.handler_direct(host, name, a, entity, key)?;
                        Ok(V::Bool(true))
                    } else {
                        let event = self.clone_object(a)?;
                        if self.own(&event, "type").undefined() {
                            self.set(event.clone(), V::text("type"), V::text(name))?;
                        }
                        self.trigger_action(host, event, entity, key)
                    }
                }
            };
        }
        match path {
            "require" => {
                let name = a.string();
                if name == "util" {
                    Ok(V::host("util"))
                } else if name == "events" {
                    Ok(V::host("events"))
                } else if name == "tera-vec3" {
                    Ok(V::host("Vec3"))
                } else if name.ends_with("/spawn") {
                    Ok(V::host("SpawnModule"))
                } else {
                    let name = name.trim_start_matches("./").trim_end_matches(".js");
                    self.require_module(host, name)
                }
            }
            "require.resolve" => Ok(a),
            "Number" => Ok(V::Num(a.number())),
            "Number.isInteger" => Ok(V::Bool(matches!(a, V::Num(n) if n.is_finite() && n.fract() == 0.0))),
            "isNaN" => Ok(V::Bool(a.number().is_nan())),
            "parseInt" => {
                let text = self.display(&a);
                let text = text.trim_start();
                let sign = if text.starts_with('-') { -1. } else { 1. };
                let text = text.trim_start_matches(['-', '+']);
                let radix = if b.undefined() {
                    if text.starts_with("0x") {
                        16
                    } else {
                        10
                    }
                } else {
                    b.integer() as u32
                };
                let text = if radix == 16 {
                    text.strip_prefix("0x").unwrap_or(text)
                } else {
                    text
                };
                let digits: String = text.chars().take_while(|v| v.is_digit(radix)).collect();
                Ok(V::Num(
                    u64::from_str_radix(&digits, radix)
                        .map(|v| v as f64 * sign)
                        .unwrap_or(f64::NAN),
                ))
            }
            "Date" | "Date.now" => Ok(V::Num(host.now as f64)),
            "RegExp" => Ok(V::Regex(
                Arc::from(a.string()),
                Arc::from(if b.undefined() {
                    String::new()
                } else {
                    b.string()
                }),
            )),
            "Set" => {
                let mut set = vec![];
                if !a.undefined() {
                    for item in self.values(a)? {
                        if !set.iter().any(|existing| self.equal(existing, &item, true)) {
                            set.push(item);
                        }
                    }
                }
                Ok(self.allocate(Heap::Set(set)))
            }
            "Map" => {
                let map = self.new_map();
                if !a.nullish() {
                    for entry in self.values(a)? {
                        let k = self.own(&entry, "0");
                        let v = self.own(&entry, "1");
                        self.map_put(map.clone(), k, v)?;
                    }
                }
                Ok(map)
            }
            "EventEmitter" => {
                let object = self.object(IndexMap::new());
                if let V::Ref(id) = object {
                    self.emitters.insert(id, IndexMap::new());
                }
                Ok(object)
            }
            "super_noop" => Ok(V::Undefined),
            "process.nextTick" => {
                self.schedule_task(host, 0, Task::Call(a, args.into_iter().skip(1).collect()))?;
                Ok(V::Undefined)
            }
            "Vec3" => {
                if matches!(self.node(&a), Some(Heap::Object(_))) {
                    self.clone_object(a)
                } else {
                    Ok(self.from_json(&json!({"x":if a.undefined(){0.}else{a.number()},"y":if b.undefined(){0.}else{b.number()},"z":args.get(2).map_or(0.,V::number)})))
                }
            }
            "Spawn" => Ok(self.object(IndexMap::from([
                ("__spawn".into(), V::Bool(true)),
                ("entity".into(), a),
                ("event".into(), args.get(3).cloned().unwrap_or(V::Undefined)),
            ]))),
            "Array.isArray" => Ok(V::Bool(matches!(self.node(&a), Some(Heap::Array(_))))),
            "Object.freeze" => Ok(a),
            "Object.keys" => {
                let values = self.keys_values(a)?;
                Ok(self.array(values))
            }
            "Object.values" => {
                let values = self
                    .keys_values(a.clone())?
                    .into_iter()
                    .map(|key| self.own(&a, &key.string()))
                    .collect();
                Ok(self.array(values))
            }
            "Object.entries" => {
                let mut values = vec![];
                for key in self.keys_values(a.clone())? {
                    let value = self.own(&a, &key.string());
                    values.push(self.array(vec![key, value]));
                }
                Ok(self.array(values))
            }
            "Object.assign" => {
                for source in args.iter().skip(1) {
                    for key in self.keys_values(source.clone())? {
                        let value = self.own(source, &key.string());
                        self.set(a.clone(), key, value)?;
                    }
                }
                Ok(a)
            }
            "JSON.parse" => {
                let value: Value = serde_json::from_str(&a.string())?;
                Ok(self.from_json(&value))
            }
            "JSON.stringify" => Ok(V::text(serde_json::to_string(&self.json(&a))?)),
            "guide_gui_show" => self.show_gui(host,&a.string(),if b.undefined(){if a.string()=="index"{self.core.gui_last_page}else{1}}else{b.integer().max(1)as usize}),
            "Math.abs" => Ok(V::Num(a.number().abs())),
            "Math.floor" => Ok(V::Num(a.number().floor())),
            "Math.ceil" => Ok(V::Num(a.number().ceil())),
            "Math.min" => Ok(V::Num(
                args.iter().map(V::number).fold(f64::INFINITY, f64::min),
            )),
            "Math.max" => Ok(V::Num(
                args.iter().map(V::number).fold(f64::NEG_INFINITY, f64::max),
            )),
            "dispatch.setTimeout" | "mod.setTimeout" | "setTimeout" => {
                Ok(V::Num(self.schedule_task(
                    host,
                    if b.number().is_finite() {
                        b.number().max(0.) as u64
                    } else {
                        0
                    },
                    Task::Call(a, args.into_iter().skip(2).collect()),
                )? as f64))
            }
            "dispatch.clearTimeout" | "mod.clearTimeout" | "clearTimeout" => {
                self.core.timers.remove(&a.integer());
                host.runtime.clone().cancel_timer(a.integer());
                Ok(V::Undefined)
            }
            "mod.clearAllTimeouts" | "mod.clearAllIntervals" => {
                self.stop_timers(host);
                Ok(V::Undefined)
            }
            "dispatch.hook" | "mod.hook" | "dispatch.hookOnce" | "mod.hookOnce" => {
                let zone = !self.variable(env, "__file").string().starts_with("core/");
                self.register_hook(host, args, zone, false)
            }
            "wire.addOpcode" => {
                host.dispatch.add_opcode(&a.string(), b.integer() as u16);
                Ok(V::Undefined)
            }
            "wire.addDefinition" => {
                let definition_value = args.get(2).context("Missing guide packet definition")?;
                let definition = if matches!(self.node(definition_value), Some(Heap::Array(_))) {
                    self.values(definition_value.clone())?
                        .iter()
                        .map(|row| {
                            format!(
                                "{} {}",
                                self.own(row, "1").string(),
                                self.own(row, "0").string()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    definition_value.string()
                };
                host.dispatch.add_definition(
                    &a.string(),
                    b.integer() as u32,
                    &definition,
                    false,
                )?;
                Ok(V::Undefined)
            }
            "mod.send" | "dispatch.send" | "dispatch.toClient" | "dispatch.toServer" => {
                let data = args.get(2).context("Missing guide packet data")?;
                #[cfg(test)] self.core.test_packets.push(json!({"time":host.now-1700000000000,"name":a.string(),"version":b.integer(),"data":self.json(data)}));
                let mut payload=self.json(data);
                if a.string()=="S_ANNOUNCE_UPDATE_NOTIFICATION"{
                    if let Some((page,total))=self.core.gui_nav{
                        let mut navigation=String::from("<br><br>");
                        if page>1{navigation.push_str(&format!("<a href=\"admincommand:/@guide gui {};\"><font color=\"#436eee\" size=\"+20\">[Prev page]</font></a>&nbsp;&nbsp;",page-1));}
                        navigation.push_str(&format!("<font color=\"#c0b94d\" size=\"+20\">&lt;{page}/{total}&gt;</font>&nbsp;&nbsp;"));
                        if page<total{navigation.push_str(&format!("<a href=\"admincommand:/@guide gui {};\"><font color=\"#436eee\" size=\"+20\">[Next page]</font></a>",page+1));}
                        payload["body"]=json!(format!("{}{}",payload["body"].as_str().unwrap_or(""),navigation));
                    }
                }
                toolbox_plugin::packet::send(
                    host.dispatch,
                    &a.string(),
                    b.integer() as u32,
                    payload,
                )?;
                Ok(V::Undefined)
            }
            "mod.command.message" => {
                #[cfg(test)]
                self.core.test_messages.push(self.display(&a));
                host.chat
                    .message(host.dispatch, Some("Guide"), &self.display(&a))?;
                Ok(V::Undefined)
            }
            "mod.command.add" => {
                self.core.commands = b;
                Ok(V::Undefined)
            }
            "mod.command.remove" => Ok(V::Undefined),
            "mod.command.exec" => {
                let line = a.string();
                let parsed = toolbox_plugin::commands::parse_args(&line)?;
                if parsed
                    .first()
                    .is_some_and(|name| name.eq_ignore_ascii_case("guide"))
                {
                    self.execute_command(host, &parsed[1..])?;
                } else {
                    self.core.pending_commands.push(line);
                }
                Ok(V::Undefined)
            }
            "mod.saveSettings" => {
                self.flush_settings(host)?;
                Ok(V::Undefined)
            }
            "mod.error" | "mod.warn" => {
                host.runtime.record_error(format!(
                    "Guide: {}",
                    args.iter()
                        .map(|v| self.display(v))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
                Ok(V::Undefined)
            }
            "console.log" => {
                host.chat.log(&format!(
                    "[Guide] {}",
                    args.iter()
                        .map(|v| self.display(v))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
                Ok(V::Undefined)
            }
            "player.isMe" | "me.is" => Ok(V::Bool(host.library.is_me(a.integer()))),
            "party.get" | "party.has" => {
                let value = host.party_member(a.integer());
                if path.ends_with(".has") {
                    Ok(V::Bool(value.is_some()))
                } else {
                    Ok(value
                        .as_ref()
                        .map(|value| self.from_json(value))
                        .unwrap_or(V::Undefined))
                }
            }
            "effect.hasAbnormality" => Ok(V::Bool(host.has_abnormality(a.integer() as u32))),
            "geometry.applyDistance" | "Spawn.applyDistance" => {
                let w = self.own(&a, "w").number();
                let angle = args.get(2).map_or(0., V::number).to_radians();
                let r = w - angle;
                for (key, offset) in [("x", r.cos() * b.number()), ("y", r.sin() * b.number())] {
                    let current = self.own(&a, key).number();
                    self.set(a.clone(), V::text(key), V::Num(current + offset))?;
                }
                Ok(a)
            }
            "guide.handleEvent" => {
                let helper = self.core.classes["event_helpers"].clone();
                let function = self.get(host, helper, V::text("handleEvent"))?;
                self.call(host, function, args, env)
            }
            "guide.emit" => Ok(V::Bool(self.trigger_key(host, &a.string(), b)?)),
            "guide.listenerCount" => {
                if a.string()=="error"{return Ok(V::Num(1.));}
                let rule = self.own(&self.rules, &a.string());
                Ok(V::Num(match self.node(&rule) {
                    Some(Heap::Array(items)) => items.len() as f64,
                    _ if !rule.undefined() => 1.,
                    _ => 0.,
                }))
            }
            "guide.eventNames" => {
                let mut keys = vec![V::text("error")];keys.extend(self.keys_values(self.rules.clone())?);
                Ok(self.array(keys))
            }
            "guide.getEventMessage" => {let helper=self.core.classes["event_helpers"].clone();let function=self.get(host,helper,V::text("getEventMessage"))?;self.call(host,function,args,env)},
            "guide_hooks.load" => {
                self.install_base_hooks(host)?;
                Ok(V::Undefined)
            }
            "guide_hooks_list.has" => Ok(V::Bool(self.core.hook_names.contains(&a.string()))),
            "guide_hooks_list.forEach" => {
                let names: Vec<_> = self.core.hook_names.iter().cloned().collect();
                for name in names {
                    let module = self.require_module(host, &format!("core/hooks/{name}"));
                    if let Ok(module) = module {
                        let debug = self.own(&module, "debug");
                        let keys = super::core::HOOKS
                            .iter()
                            .find(|(n, _, _, _)| *n == name)
                            .map(|(_, _, _, keys)| *keys)
                            .unwrap_or(&[]);
                        let value = self.from_json(&json!({"keys":keys}));
                        self.set(value.clone(), V::text("debug"), debug)?;
                        self.call(host, a.clone(), vec![value], env)?;
                    }
                }
                Ok(V::Undefined)
            }
            "zone.load" => {
                let zone = if a.undefined() {
                    self.core.zone.clone()
                } else {
                    a.string()
                };
                self.load_guide(host, zone, b.truthy())?;
                Ok(V::Undefined)
            }
            "zone.unload" => {
                self.clear_guide(host)?;
                Ok(V::Undefined)
            }
            "lang.init" => {
                self.refresh_language(host)?;
                Ok(V::Undefined)
            }
            "lang.getEventText" => {
                for key in [
                    format!("message_{}", self.core.language.to_uppercase()),
                    format!("message_{}", self.core.language),
                    "message".into(),
                    format!("text_{}", self.core.language.to_uppercase()),
                    format!("text_{}", self.core.language),
                    "text".into(),
                ] {
                    let value = self.own(&a, &key);
                    if value.truthy() {
                        return Ok(value);
                    }
                }
                Ok(V::Undefined)
            }
            "proto.getData" => {
                let name = a.string();
                let version = super::packet_version(&name, host.patch);
                Ok(self.array(vec![
                    a,
                    if version == 0 {
                        V::text("raw")
                    } else {
                        V::Num(version as f64)
                    },
                ]))
            }
            "speech.play" => {
                if let Some(engine) = host.engine.upgrade() {
                    engine.speech.say(
                        &a.string(),
                        &self.settings_json()["speech"],
                        &self.core.language,
                    );
                }
                Ok(V::Undefined)
            }
            "speech.stop" => {
                if let Some(engine) = host.engine.upgrade() {
                    engine.speech.clear();
                }
                Ok(V::Undefined)
            }
            "util.format" => {
                let mut text = a.string();
                for value in args.iter().skip(1) {
                    if let Some(i) = text.find("%s").or_else(|| text.find("%d")) {
                        text.replace_range(i..i + 2, &self.display(value));
                    } else {
                        text.push(' ');
                        text.push_str(&self.display(value));
                    }
                }
                Ok(V::text(text))
            }
            "party_marker_update" => {
                let markers = self.own(&a, "markers");
                let map = self.own(&self.core.handler_data, "markers");
                self.clear_map(map.clone())?;
                for marker in self.values(markers)? {
                    let target = self.own(&marker, "target");
                    self.map_put(map.clone(), target, marker)?;
                }
                Ok(V::Undefined)
            }
            _ => bail!("Unsupported native guide interface {path}"),
        }
    }
    pub fn execute_command(&mut self, host: &mut Host<'_>, args: &[String]) -> Result<()> {
        if args.first().is_some_and(|name|name.eq_ignore_ascii_case("gui")||name.eq_ignore_ascii_case("ui"))&&args.len()>1{
            self.show_gui(host,"index",args[1].parse::<usize>().unwrap_or(1).max(1))?;return Ok(());
        }
        let commands = self.core.commands.clone();
        let action = args.first().map(String::as_str).unwrap_or("$none");
        let key = self
            .keys_values(commands.clone())?
            .iter()
            .map(V::string)
            .find(|key| key.eq_ignore_ascii_case(action));
        let (function, values) = if let Some(key) = key {
            (
                self.own(&commands, &key),
                args.iter().skip(1).map(V::text).collect(),
            )
        } else {
            (
                self.own(&commands, "$default"),
                args.iter().map(V::text).collect(),
            )
        };
        self.call(host, function, values, self.global)?;
        self.core.command_changed = true;
        self.flush_settings(host)?;
        Ok(())
    }
    pub fn flush_settings(&mut self, host: &Host<'_>) -> Result<()> {
        let data = self.settings_json();
        host.settings.mutate(false, |saved| {
            *saved = data;
            Ok(())
        })?;
        host.settings.save()?;
        self.core.settings_flushed_rev = Some(host.settings.revision());
        self.core.command_changed = false;
        Ok(())
    }
    fn show_gui(&mut self,host:&mut Host<'_>,section:&str,page:usize)->Result<V>{
        let complete=self.own(&self.core.settings,"dungeons");
        let (page,total)=if section=="index"{let keys=self.keys_values(complete.clone())?;let total=keys.len().div_ceil(24).max(1);let page=page.clamp(1,total);let rows=keys.into_iter().skip((page-1)*24).take(24).map(|key|{let value=self.own(&complete,&key.string());(key.string(),value)}).collect();let subset=self.object(rows);self.set(self.core.settings.clone(),V::text("dungeons"),subset)?;self.core.gui_last_page=page;self.core.gui_nav=(total>1).then_some((page,total));(page,total)}else{self.core.gui_nav=None;(page,1)};
        let result=self.call(host,self.core.gui_original.clone(),vec![V::text(section),V::Num(page as f64)],self.global);
        self.set(self.core.settings.clone(),V::text("dungeons"),complete)?;self.core.gui_nav=None;let _=total;result
    }
}
