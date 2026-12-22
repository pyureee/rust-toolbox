//! Values shared by statically compiled guide callbacks. No source evaluator.
//! Arena identities preserve closure/object aliasing; tracing reclaims temporary
//! packet values and cyclic guide objects after each outer callback.
use super::{compiled, Engine};
use crate::{
    chat::Chat,
    game_model::Model,
    library_state::Library,
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{bail, Context as _, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};
use toolbox_core::{Dispatch, FieldValue};

#[derive(Clone, Debug)]
pub(super) enum V {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Big(i128),
    Text(Arc<str>),
    Ref(usize),
    Function(usize, usize),
    Host(Arc<str>),
    Method(Arc<(V, Arc<str>)>),
    Class(Arc<Class>),
    Regex(Arc<str>, Arc<str>),
}
#[derive(Clone, Debug)]
pub(super) struct Class {
    pub constructor: Option<usize>,
    pub parent: usize,
    pub super_class: Option<V>,
    pub methods: Vec<(&'static str, usize)>,
    pub getters: Vec<(&'static str, usize)>,
    pub setters: Vec<(&'static str, usize)>,
}
impl V {
    pub fn text(s: impl AsRef<str>) -> Self {
        Self::Text(Arc::from(s.as_ref()))
    }
    pub fn host(s: impl AsRef<str>) -> Self {
        Self::Host(Arc::from(s.as_ref()))
    }
    pub fn undefined(&self) -> bool {
        matches!(self, Self::Undefined)
    }
    pub fn nullish(&self) -> bool {
        matches!(self, Self::Undefined | Self::Null)
    }
    pub fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(v) => *v,
            Self::Num(v) => *v != 0. && !v.is_nan(),
            Self::Big(v) => *v != 0,
            Self::Text(v) => !v.is_empty(),
            _ => true,
        }
    }
    pub fn number(&self) -> f64 {
        match self {
            Self::Null => 0.,
            Self::Bool(v) => u8::from(*v) as f64,
            Self::Num(v) => *v,
            Self::Big(v) => *v as f64,
            Self::Text(v) => {
                let v = v.trim();
                if v.is_empty() {
                    0.
                } else {
                    v.parse().unwrap_or(f64::NAN)
                }
            }
            _ => f64::NAN,
        }
    }
    pub fn integer(&self) -> u64 {
        match self {
            Self::Big(v) => *v as u64,
            Self::Text(v) => v.parse().unwrap_or(0),
            _ => self.number() as u64,
        }
    }
    pub fn string(&self) -> String {
        match self {
            Self::Undefined => "undefined".into(),
            Self::Null => "null".into(),
            Self::Bool(v) => v.to_string(),
            Self::Num(v) => crate::js_number::display(*v),
            Self::Big(v) => v.to_string(),
            Self::Text(v) => v.to_string(),
            Self::Function(..) | Self::Method(_) => "function".into(),
            _ => "[object Object]".into(),
        }
    }
}
#[derive(Clone)]
pub(super) enum Heap {
    Object(IndexMap<String, V>),
    Array(Vec<V>),
    Set(Vec<V>),
    Map(Vec<(V, V)>),
    Env {
        parent: Option<usize>,
        values: IndexMap<String, V>,
    },
    Bound {
        function: V,
        args: Vec<V>,
        this: Option<V>,
    },
}
pub(super) enum ObjectPart {
    Entry(V, V),
    Spread(V),
}
pub(super) struct Host<'a> {
    pub engine: Weak<Engine>,
    pub dispatch: &'a mut Dispatch,
    pub runtime: Runtime,
    pub owner: Owner,
    pub settings: Arc<Settings>,
    pub library: Arc<Library>,
    pub model: Arc<Model>,
    pub chat: Arc<Chat>,
    pub now: u64,
    pub patch: u32,
    pub protocol: u32,
    pub server_name: String,
    pub language: String,
}
pub(super) struct Context {
    heap: Vec<Option<Heap>>,
    free: Vec<usize>,
    pub global: usize,
    pub modules: HashMap<String, V>,
    constants: HashMap<usize, Arc<Value>>,
    pub rules: V,
    pub last_entity: V,
    pub core: super::core::Core,
    pub(super) emitters: HashMap<usize, IndexMap<String, Vec<V>>>,
    accessors: HashMap<usize, (IndexMap<String, V>, IndexMap<String, V>)>,
    budget: usize,
    allocations_since_collect:usize,
    force_collect:bool,
}
impl Default for Context {
    fn default() -> Self {
        let mut ctx = Self {
            heap: vec![],
            free: vec![],
            global: 0,
            modules: HashMap::new(),
            constants: HashMap::new(),
            rules: V::Undefined,
            last_entity: V::Null,
            core: Default::default(),
            emitters: HashMap::new(),
            accessors: HashMap::new(),
            budget: 0,
            allocations_since_collect:0,
            force_collect:false,
        };
        ctx.global = ctx.alloc(Heap::Env {
            parent: None,
            values: IndexMap::new(),
        });
        for key in [
            "require",
            "Object",
            "Array",
            "Math",
            "Number",
            "parseInt",
            "isNaN",
            "Date",
            "Set",
            "Map",
            "Vec3",
            "RegExp",
            "JSON",
            "setTimeout",
            "clearTimeout",
            "global",
            "console",
            "process",
        ] {
            ctx.declare(ctx.global, key, V::host(key));
        }
        ctx.declare(ctx.global, "undefined", V::Undefined);
        ctx.declare(ctx.global, "NaN", V::Num(f64::NAN));
        ctx.declare(ctx.global, "Infinity", V::Num(f64::INFINITY));
        for (key, value) in [
            ("SP", 1.),
            ("ES", 2.),
            ("spt", 31.),
            ("spg", 42.),
            ("spb", 43.),
            ("spr", 44.),
            ("spi", 66.),
            ("spn", 49.),
        ] {
            ctx.declare(ctx.global, key, V::Num(value));
        }
        for (key, value) in super::data()["colors"].as_object().into_iter().flatten() {
            let value = ctx.from_json(value);
            ctx.declare(ctx.global, key, value);
        }
        ctx
    }
}
impl Context {
    pub fn begin(&mut self) {
        self.budget = 1_000_000;
    }
    pub fn step(&mut self) -> Result<()> {
        anyhow::ensure!(self.budget > 0, "Compiled guide operation budget exhausted");
        self.budget -= 1;
        Ok(())
    }
    fn alloc(&mut self, heap: Heap) -> usize {
        self.allocations_since_collect+=1;
        if let Some(id) = self.free.pop() {
            self.heap[id] = Some(heap);
            id
        } else {
            let id = self.heap.len();
            self.heap.push(Some(heap));
            id
        }
    }
    pub fn node(&self, v: &V) -> Option<&Heap> {
        if let V::Ref(id) = v {
            self.heap.get(*id)?.as_ref()
        } else {
            None
        }
    }
    pub fn array(&mut self, values: Vec<V>) -> V {
        V::Ref(self.alloc(Heap::Array(values)))
    }
    pub fn object(&mut self, values: IndexMap<String, V>) -> V {
        V::Ref(self.alloc(Heap::Object(values)))
    }
    pub fn child(&mut self, parent: usize) -> usize {
        self.alloc(Heap::Env {
            parent: Some(parent),
            values: IndexMap::new(),
        })
    }
    pub fn declare(&mut self, env: usize, name: &str, value: V) {
        if let Some(Heap::Env { values, .. }) = &mut self.heap[env] {
            values.insert(name.into(), value);
        }
    }
    pub fn variable(&self, mut env: usize, name: &str) -> V {
        loop {
            match &self.heap[env] {
                Some(Heap::Env { parent, values }) => {
                    if let Some(value) = values.get(name) {
                        return value.clone();
                    }
                    if let Some(next) = parent {
                        env = *next;
                    } else {
                        return V::Undefined;
                    }
                }
                _ => return V::Undefined,
            }
        }
    }
    pub fn assign(&mut self, mut env: usize, name: &str, value: V) {
        loop {
            match &mut self.heap[env] {
                Some(Heap::Env { parent, values }) => {
                    if values.contains_key(name) || parent.is_none() {
                        values.insert(name.into(), value);
                        return;
                    }
                    env = parent.unwrap();
                }
                _ => return,
            }
        }
    }
    pub fn object_parts(&mut self, parts: Vec<ObjectPart>) -> Result<V> {
        let mut values = IndexMap::new();
        for part in parts {
            match part {
                ObjectPart::Entry(key, value) => {
                    values.insert(self.display(&key), value);
                }
                ObjectPart::Spread(value) => {
                    for key in self.keys_values(value.clone())? {
                        let name = self.display(&key);
                        values.insert(name.clone(), self.own(&value, &name));
                    }
                }
            }
        }
        Ok(self.object(values))
    }
    pub fn constant(&mut self, id: usize) -> Result<V> {
        let value = if let Some(value) = self.constants.get(&id) {
            value.clone()
        } else {
            let value:Arc<Value> = Arc::new(serde_json::from_str(compiled::CONSTANTS[id])?);
            self.constants.insert(id, value.clone());
            value
        };
        Ok(self.from_json(&value))
    }
    pub fn from_json(&mut self, value: &Value) -> V {
        match value {
            Value::Null => V::Null,
            Value::Bool(v) => V::Bool(*v),
            Value::Number(v) => V::Num(v.as_f64().unwrap_or(f64::NAN)),
            Value::String(v) => V::text(v),
            Value::Array(v) => {
                let values = v.iter().map(|v| self.from_json(v)).collect();
                self.array(values)
            }
            Value::Object(v) => {
                let mut values = IndexMap::new();
                for (key, value) in v {
                    let value = if ["gameId", "target", "source", "dbid", "replaceId"]
                        .contains(&key.as_str())
                    {
                        value
                            .as_u64().or_else(||value.as_str()?.parse().ok())
                            .map(|v| V::Big(v as i128))
                            .unwrap_or_else(|| self.from_json(value))
                    } else {
                        self.from_json(value)
                    };
                    values.insert(key.clone(), value);
                }
                self.object(values)
            }
        }
    }
    pub fn from_field(&mut self, value: &FieldValue) -> V {
        match value {
            FieldValue::UInt64(v) => V::Big(*v as i128),
            FieldValue::Int64(v) => V::Big(*v as i128),
            FieldValue::Array(v) => {
                let values = v.iter().map(|v| self.from_field(v)).collect();
                self.array(values)
            }
            FieldValue::Object(v) => {
                let values = v
                    .iter()
                    .map(|(k, v)| (k.to_string(), self.from_field(v)))
                    .collect();
                self.object(values)
            }
            _ => self.from_json(&crate::game_model::value(value)),
        }
    }
    pub fn fields(&mut self, fields: &crate::game_model::Packet) -> V {
        let values = fields
            .iter()
            .map(|(k, v)| (k.to_string(), self.from_field(v)))
            .collect();
        self.object(values)
    }
    pub fn json(&self, value: &V) -> Value {
        self.json_inner(value, &mut HashSet::new())
    }
    fn json_inner(&self, value: &V, seen: &mut HashSet<usize>) -> Value {
        match value {
            V::Null | V::Undefined => Value::Null,
            V::Bool(v) => json!(v),
            V::Num(v) => json!(v),
            V::Big(v) => u64::try_from(*v)
                .map(|v| json!(v))
                .unwrap_or_else(|_| json!(v.to_string())),
            V::Text(v) => json!(v.as_ref()),
            V::Ref(id) => {
                if !seen.insert(*id) {
                    return Value::Null;
                }
                let result = match self.node(value) {
                    Some(Heap::Object(v)) => Value::Object(
                        v.iter()
                            .filter(|(_, v)| {
                                !matches!(
                                    v,
                                    V::Function(..) | V::Method(_) | V::Host(_) | V::Undefined
                                )
                            })
                            .map(|(k, v)| (k.clone(), self.json_inner(v, seen)))
                            .collect(),
                    ),
                    Some(Heap::Array(v) | Heap::Set(v)) => {
                        Value::Array(v.iter().map(|v| self.json_inner(v, seen)).collect())
                    }
                    _ => Value::Null,
                };
                seen.remove(id);
                result
            }
            _ => Value::Null,
        }
    }
    pub fn display(&self, value: &V) -> String {
        match self.node(value) {
            Some(Heap::Array(values)) => values
                .iter()
                .map(|v| {
                    if v.nullish() {
                        String::new()
                    } else {
                        self.display(v)
                    }
                })
                .collect::<Vec<_>>()
                .join(","),
            _ => value.string(),
        }
    }
    pub fn own(&self, value: &V, key: &str) -> V {
        match self.node(value) {
            Some(Heap::Object(values)) => values.get(key).cloned().unwrap_or(V::Undefined),
            Some(Heap::Array(values)) => {
                if key == "length" {
                    V::Num(values.len() as f64)
                } else {
                    key.parse::<usize>()
                        .ok()
                        .and_then(|i| values.get(i))
                        .cloned()
                        .unwrap_or(V::Undefined)
                }
            }
            Some(Heap::Set(values)) => {
                if key == "size" {
                    V::Num(values.len() as f64)
                } else {
                    V::Undefined
                }
            }
            Some(Heap::Map(values)) => {
                if key == "size" {
                    V::Num(values.len() as f64)
                } else {
                    V::Undefined
                }
            }
            _ => V::Undefined,
        }
    }
    pub fn get(&mut self, host: &mut Host<'_>, value: V, key: V) -> Result<V> {
        anyhow::ensure!(!value.nullish(),"Cannot read properties of {}",value.string());
        let key = self.display(&key);
        if let V::Host(path) = &value {
            return self.host_get(host, path, &key);
        }
        if let V::Ref(id) = &value {
            if let Some(getter) = self
                .accessors
                .get(id)
                .and_then(|(getters, _)| getters.get(&key))
                .cloned()
            {
                return self.invoke_this(host, getter, value, vec![], self.global);
            }
        }
        let own = self.own(&value, &key);
        if matches!(own, V::Function(..)) {
            return Ok(V::Ref(self.alloc(Heap::Bound {
                function: own,
                args: vec![],
                this: Some(value),
            })));
        }
        if !own.undefined() {
            return Ok(own);
        }
        if let V::Text(text) = &value {
            if key == "length" {
                return Ok(V::Num(text.encode_utf16().count() as f64));
            }
        }
        if matches!(value, V::Regex(..)) && key == "exec" {
            return Ok(V::Method(Arc::new((value, Arc::from("exec")))));
        }
        if [
            "bind",
            "call",
            "toString",
            "toFixed",
            "toLowerCase",
            "toUpperCase",
            "substr",
            "padStart",
            "join",
            "replace",
            "includes",
            "indexOf",
            "push",
            "pop",
            "shift",
            "unshift",
            "splice",
            "split",
            "slice",
            "forEach",
            "some",
            "every",
            "filter",
            "map",
            "flat",
            "flatMap",
            "sort",
            "reduce",
            "add",
            "delete",
            "has",
            "get",
            "set",
            "clear",
            "values",
            "keys",
            "entries",
            "on",
            "emit",
            "removeAllListeners",
            "clone",
            "angleTo",
            "dist2D",
            "getTime",
            "valueOf",
            "item",
            "marker",
            "point",
            "vector",
            "circle",
            "semicircle",
            "semi",
        ]
        .contains(&key.as_str())
        {
            return Ok(V::Method(Arc::new((value, Arc::from(key)))));
        }
        Ok(V::Undefined)
    }
    pub fn set_prop(
        &mut self,
        host: &mut Host<'_>,
        value: V,
        key: V,
        next: V,
        env: usize,
    ) -> Result<()> {
        if let V::Ref(id) = &value {
            let name = self.display(&key);
            if let Some(setter) = self
                .accessors
                .get(id)
                .and_then(|(_, setters)| setters.get(&name))
                .cloned()
            {
                self.invoke_this(host, setter, value, vec![next], env)?;
                return Ok(());
            }
        }
        self.set(value, key, next)
    }
    pub fn set(&mut self, value: V, key: V, next: V) -> Result<()> {
        let key = self.display(&key);
        if let V::Host(path) = value {
            return self.host_set(&path, &key, next);
        }
        let V::Ref(id) = value else {
            bail!("Guide assignment to non-object")
        };
        match self.heap[id].as_mut().context("Expired guide object")? {
            Heap::Object(values) => {
                values.insert(key, next);
            }
            Heap::Array(values) => {
                if key == "length" {
                    let size = next.integer() as usize;
                    anyhow::ensure!(size < 1_000_000, "Guide array too large");
                    values.resize(size, V::Undefined);
                } else {
                    let index = key.parse::<usize>().context("Invalid array index")?;
                    anyhow::ensure!(index < 1_000_000, "Guide array index too large");
                    if index >= values.len() {
                        values.resize(index + 1, V::Undefined);
                    }
                    values[index] = next;
                }
            }
            _ => bail!("Guide assignment to unsupported object"),
        };
        Ok(())
    }
    pub fn delete(&mut self, value: V, key: V) -> Result<V> {
        let key = self.display(&key);
        if matches!(&value, V::Host(path) if path.as_ref() == "global") {
            if let Some(Heap::Env { values, .. }) = &mut self.heap[self.global] {
                values.shift_remove(&key);
            }
            return Ok(V::Bool(true));
        }
        if let V::Ref(id) = value {
            if let Some(Heap::Object(values)) = &mut self.heap[id] {
                values.shift_remove(&key);
            }
        }
        Ok(V::Bool(true))
    }
    pub fn values(&self, value: V) -> Result<Vec<V>> {
        match self.node(&value) {
            Some(Heap::Array(values) | Heap::Set(values)) => Ok(values.clone()),
            Some(Heap::Map(values)) => Ok(values.iter().map(|(_, v)| v.clone()).collect()),
            Some(Heap::Object(values)) => Ok(values.values().cloned().collect()),
            _ if value.nullish() => Ok(vec![]),
            _ => bail!("Guide value is not iterable"),
        }
    }
    pub fn keys_values(&self, value: V) -> Result<Vec<V>> {
        let mut keys: Vec<String> = match self.node(&value) {
            Some(Heap::Object(values)) => values.keys().cloned().collect(),
            Some(Heap::Array(values)) => (0..values.len()).map(|i| i.to_string()).collect(),
            _ => vec![],
        };
        keys.sort_by(|a, b| {
            let n = |s: &str| {
                s.parse::<u32>()
                    .ok()
                    .filter(|v| *v != u32::MAX && v.to_string() == s)
            };
            match (n(a), n(b)) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            }
        });
        Ok(keys.iter().map(V::text).collect())
    }
    pub fn equal(&self, a: &V, b: &V, strict: bool) -> bool {
        match (a, b) {
            (V::Undefined, V::Undefined) | (V::Null, V::Null) => true,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::Text(a), V::Text(b)) => a == b,
            (V::Num(a), V::Num(b)) => a == b,
            (V::Big(a), V::Big(b)) => a == b,
            (V::Ref(a), V::Ref(b)) => a == b,
            (V::Function(a, e), V::Function(b, f)) => a == b && e == f,
            _ if !strict && a.nullish() && b.nullish() => true,
            _ if !strict && !matches!(a, V::Ref(_)) && !matches!(b, V::Ref(_)) => {
                a.number() == b.number()
            }
            _ => false,
        }
    }
    pub fn unary(&self, op: &str, value: V) -> Result<V> {
        Ok(match op {
            "!" => V::Bool(!value.truthy()),
            "-" => match value {
                V::Big(v) => V::Big(-v),
                _ => V::Num(-value.number()),
            },
            "+" => V::Num(value.number()),
            "~" => V::Num((!to_i32(value.number())) as f64),
            "typeof" => V::text(match value {
                V::Undefined => "undefined",
                V::Bool(_) => "boolean",
                V::Num(_) => "number",
                V::Big(_) => "bigint",
                V::Text(_) => "string",
                V::Function(..) | V::Method(_) => "function",
                _ if self.is_function(&value) => "function",
                _ => "object",
            }),
            "void" => V::Undefined,
            "delete" => V::Bool(true),
            _ => bail!("Unsupported compiled unary operator {op}"),
        })
    }
    pub fn binary(&self, op: &str, a: V, b: V) -> Result<V> {
        let x = a.number();
        let y = b.number();
        Ok(match op {
            "==" => V::Bool(self.equal(&a, &b, false)),
            "!=" => V::Bool(!self.equal(&a, &b, false)),
            "===" => V::Bool(self.equal(&a, &b, true)),
            "!==" => V::Bool(!self.equal(&a, &b, true)),
            "+" if matches!(a, V::Text(_)) || matches!(b, V::Text(_)) => {
                V::text(self.display(&a) + &self.display(&b))
            }
            "+" => V::Num(x + y),
            "-" => V::Num(x - y),
            "*" => V::Num(x * y),
            "/" => V::Num(x / y),
            "%" => V::Num(x % y),
            "<" => V::Bool(if matches!((&a, &b), (V::Text(_), V::Text(_))) {
                a.string() < b.string()
            } else {
                x < y
            }),
            ">" => V::Bool(if matches!((&a, &b), (V::Text(_), V::Text(_))) {
                a.string() > b.string()
            } else {
                x > y
            }),
            "<=" => V::Bool(x <= y),
            ">=" => V::Bool(x >= y),
            "&" => V::Num((to_i32(x) & to_i32(y)) as f64),
            "|" => V::Num((to_i32(x) | to_i32(y)) as f64),
            "^" => V::Num((to_i32(x) ^ to_i32(y)) as f64),
            "<<" => V::Num(to_i32(x).wrapping_shl(to_i32(y) as u32 & 31) as f64),
            ">>" => V::Num((to_i32(x) >> (to_i32(y) as u32 & 31)) as f64),
            ">>>" => V::Num(((to_i32(x) as u32) >> (to_i32(y) as u32 & 31)) as f64),
            "in" => V::Bool(!self.own(&b, &self.display(&a)).undefined()),
            _ => bail!("Unsupported compiled binary operator {op}"),
        })
    }
    pub fn call(
        &mut self,
        host: &mut Host<'_>,
        function: V,
        args: Vec<V>,
        env: usize,
    ) -> Result<V> {
        self.step()?;
        match function {
            V::Function(id, parent) => compiled::invoke(self, host, id, parent, &args),
            V::Host(path) => self.host_call(host, &path, args, env),
            V::Method(method) => self.method(host, method.0.clone(), &method.1, args, env),
            V::Class(class) => {
                let mut methods = IndexMap::new();
                let mut getters = IndexMap::new();
                let mut setters = IndexMap::new();
                let mut is_emitter = false;
                let mut super_ctor: Option<(usize, usize)> = None;
                if let Some(super_class) = &class.super_class {
                    match super_class {
                        V::Host(name) if name.as_ref() == "EventEmitter" => {
                            is_emitter = true;
                        }
                        V::Class(parent_class) => {
                            for (name, id) in &parent_class.methods {
                                methods.insert((*name).into(), V::Function(*id, parent_class.parent));
                            }
                            for (name, id) in &parent_class.getters {
                                getters.insert((*name).into(), V::Function(*id, parent_class.parent));
                            }
                            for (name, id) in &parent_class.setters {
                                setters.insert((*name).into(), V::Function(*id, parent_class.parent));
                            }
                            if let Some(cid) = parent_class.constructor {
                                super_ctor = Some((cid, parent_class.parent));
                            }
                        }
                        _ => {}
                    }
                }
                for (name, id) in &class.methods {
                    methods.insert((*name).into(), V::Function(*id, class.parent));
                }
                for (name, id) in &class.getters {
                    getters.insert((*name).into(), V::Function(*id, class.parent));
                }
                for (name, id) in &class.setters {
                    setters.insert((*name).into(), V::Function(*id, class.parent));
                }
                let object = self.object(methods);
                if let V::Ref(id) = object {
                    if is_emitter {
                        self.emitters.insert(id, IndexMap::new());
                    }
                    if !getters.is_empty() || !setters.is_empty() {
                        self.accessors.insert(id, (getters, setters));
                    }
                }
                if let Some(id) = class.constructor {
                    let frame = self.child(class.parent);
                    self.declare(frame, "this", object.clone());
                    let super_fn = if let Some((cid, cpar)) = super_ctor {
                        V::Ref(self.alloc(Heap::Bound {
                            function: V::Function(cid, cpar),
                            args: vec![],
                            this: Some(object.clone()),
                        }))
                    } else {
                        V::host("super_noop")
                    };
                    self.declare(frame, "super", super_fn);
                    compiled::invoke(self, host, id, frame, &args)?;
                }
                Ok(object)
            }
            V::Ref(id) => {
                if let Some(Heap::Bound {
                    function,
                    args: prefix,
                    this,
                }) = self.heap[id].clone()
                {
                    let mut combined = prefix;
                    combined.extend(args);
                    if let Some(this) = this {
                        self.invoke_this(host, function, this, combined, env)
                    } else {
                        self.call(host, function, combined, env)
                    }
                } else {
                    bail!("Guide object is not a function")
                }
            }
            _ => bail!("Guide attempted to call undefined/non-function"),
        }
    }
    fn invoke_this(
        &mut self,
        host: &mut Host<'_>,
        function: V,
        this: V,
        args: Vec<V>,
        env: usize,
    ) -> Result<V> {
        if let V::Function(id, parent) = function {
            let frame = self.child(parent);
            self.declare(frame, "this", this);
            compiled::invoke(self, host, id, frame, &args)
        } else {
            self.call(host, function, args, env)
        }
    }
    fn method(
        &mut self,
        host: &mut Host<'_>,
        receiver: V,
        name: &str,
        args: Vec<V>,
        env: usize,
    ) -> Result<V> {
        let first = args.first().cloned().unwrap_or(V::Undefined);
        match name {
            "bind" => Ok(V::Ref(self.alloc(Heap::Bound {
                function: receiver,
                args: args.into_iter().skip(1).collect(),
                this: None,
            }))),
            "call" => self.invoke_this(
                host,
                receiver,
                first,
                args.into_iter().skip(1).collect(),
                env,
            ),
            "toLowerCase" => Ok(V::text(self.display(&receiver).to_lowercase())),
            "toUpperCase" => Ok(V::text(self.display(&receiver).to_uppercase())),
            "padStart"=>{let text=self.display(&receiver);let wanted=(first.integer()as usize).min(1_000_000);let pad=args.get(1).map(|v|self.display(v)).unwrap_or(" ".into());if text.chars().count()>=wanted||pad.is_empty(){Ok(V::text(text))}else{let missing=wanted-text.chars().count();let prefix:String=pad.chars().cycle().take(missing).collect();Ok(V::text(prefix+&text))}},
            "substr" => {
                let text = self.display(&receiver);
                let chars: Vec<_> = text.chars().collect();
                let begin = first.number() as i64;
                let begin = if begin < 0 {
                    (chars.len() as i64 + begin).max(0) as usize
                } else {
                    (begin as usize).min(chars.len())
                };
                let count = args
                    .get(1)
                    .map_or(chars.len() - begin, |v| v.integer() as usize)
                    .min(chars.len() - begin);
                Ok(V::text(
                    chars[begin..begin + count].iter().collect::<String>(),
                ))
            }
            "join" => {
                let separator = if first.undefined() {
                    ",".into()
                } else {
                    self.display(&first)
                };
                Ok(V::text(
                    self.values(receiver)?
                        .iter()
                        .map(|v| {
                            if v.nullish() {
                                String::new()
                            } else {
                                self.display(v)
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(&separator),
                ))
            }
            "replace" => self.replace(
                host,
                receiver,
                first,
                args.get(1).cloned().unwrap_or(V::Undefined),
                env,
            ),
            "exec" => match receiver {
                V::Regex(pattern, _) => self.exec_message(&pattern, &self.display(&first)),
                other => self.host_method(host, other, name, args, env),
            },
            "toString" => Ok(V::text(self.display(&receiver))),
            "toFixed" => Ok(V::text(format!(
                "{:.*}",
                (first.integer() as usize).min(100),
                receiver.number()
            ))),
            "getTime" | "valueOf" => Ok(receiver),
            "includes" | "indexOf" => {
                let index = if let V::Text(text) = &receiver {
                    text.find(&self.display(&first))
                } else {
                    self.values(receiver.clone())?
                        .iter()
                        .position(|v| self.equal(v, &first, true))
                };
                Ok(if name == "includes" {
                    V::Bool(index.is_some())
                } else {
                    V::Num(index.map_or(-1., |v| v as f64))
                })
            }
            "split" => {
                let text = self.display(&receiver);
                let parts: Vec<V> = if first.undefined() {
                    vec![V::text(text)]
                } else {
                    let sep = self.display(&first);
                    if sep.is_empty() {
                        text.chars().map(|v| V::text(v.to_string())).collect()
                    } else {
                        text.split(&sep).map(V::text).collect()
                    }
                };
                Ok(self.array(parts))
            }
            "slice" => {
                let values = self.values(receiver)?;
                let n = values.len() as i64;
                let bound = |v: V, default: i64| {
                    if v.undefined() {
                        default
                    } else {
                        let v = v.number() as i64;
                        if v < 0 {
                            (n + v).max(0)
                        } else {
                            v.min(n)
                        }
                    }
                };
                let start = bound(first, 0) as usize;
                let end = bound(args.get(1).cloned().unwrap_or(V::Undefined), n).max(start as i64)
                    as usize;
                Ok(self.array(values[start..end].to_vec()))
            }
            "push" | "unshift" | "pop" | "shift" | "splice" => {
                let V::Ref(id) = receiver else {
                    bail!("Array mutation on non-array")
                };
                let Some(Heap::Array(values)) = &mut self.heap[id] else {
                    bail!("Array mutation on non-array")
                };
                match name {
                    "push" => {
                        values.extend(args);
                        Ok(V::Num(values.len() as f64))
                    }
                    "unshift" => {
                        values.splice(0..0, args);
                        Ok(V::Num(values.len() as f64))
                    }
                    "pop" => Ok(values.pop().unwrap_or(V::Undefined)),
                    "shift" => Ok(if values.is_empty() {
                        V::Undefined
                    } else {
                        values.remove(0)
                    }),
                    _ => {
                        let start = (first.number() as usize).min(values.len());
                        let length = args
                            .get(1)
                            .map_or(values.len() - start, |v| v.integer() as usize)
                            .min(values.len() - start);
                        let removed: Vec<_> = values
                            .splice(start..start + length, args.into_iter().skip(2))
                            .collect();
                        Ok(self.array(removed))
                    }
                }
            }
            "forEach" | "map" | "filter" | "some" | "every" | "flatMap" | "reduce" => {
                let values = self.values(receiver.clone())?;
                let keys:Vec<V>=match self.node(&receiver){Some(Heap::Map(values))=>values.iter().map(|(key,_)|key.clone()).collect(),Some(Heap::Set(values))=>values.clone(),_=>(0..values.len()).map(|i|V::Num(i as f64)).collect()};
                let mut output = vec![];
                let mut accumulator = args.get(1).cloned().unwrap_or(V::Undefined);
                let mut index = 0;
                if name == "reduce" && accumulator.undefined() {
                    accumulator = values.first().cloned().context("Empty guide reduce")?;
                    index = 1;
                }
                for (i, value) in values.into_iter().enumerate().skip(index) {
                    let call_args = if name == "reduce" {
                        vec![
                            accumulator.clone(),
                            value.clone(),
                            V::Num(i as f64),
                            receiver.clone(),
                        ]
                    } else {
                        vec![value.clone(), keys[i].clone(), receiver.clone()]
                    };
                    let result = self.call(host, first.clone(), call_args, env)?;
                    match name {
                        "reduce" => accumulator = result,
                        "filter" if result.truthy() => output.push(value),
                        "map" => output.push(result),
                        "flatMap" => {
                            if let Some(Heap::Array(inner)) = self.node(&result) {
                                output.extend(inner.iter().cloned());
                            } else {
                                output.push(result);
                            }
                        }
                        "some" if result.truthy() => return Ok(V::Bool(true)),
                        "every" if !result.truthy() => return Ok(V::Bool(false)),
                        _ => {}
                    }
                }
                Ok(match name {
                    "reduce" => accumulator,
                    "some" => V::Bool(false),
                    "every" => V::Bool(true),
                    "forEach" => V::Undefined,
                    _ => self.array(output),
                })
            }
            "flat" => {
                let depth = if first.undefined() {
                    1usize
                } else {
                    first.number().max(0.) as usize
                };
                let values = self.values(receiver)?;
                let mut output = Vec::new();
                self.flatten_array(values, depth, &mut output);
                Ok(self.array(output))
            }
            "sort" => {
                let V::Ref(id) = receiver.clone() else {
                    bail!("Array sort on non-array")
                };
                let items = match self.heap[id].as_ref() {
                    Some(Heap::Array(values)) => values.clone(),
                    _ => bail!("Array sort on non-array"),
                };
                let sorted = self.merge_sort(host, items, &first, env)?;
                self.heap[id] = Some(Heap::Array(sorted));
                Ok(receiver)
            }
            "has" | "get" | "set" | "add" | "delete" | "clear" => {
                let V::Ref(id) = receiver.clone() else {
                    return self.host_method(host, receiver, name, args, env);
                };
                let snapshot = self.heap[id].clone();
                match snapshot {
                    Some(Heap::Set(mut values)) => {
                        let index = values.iter().position(|v| self.equal(v, &first, true));
                        let result = match name {
                            "has" => V::Bool(index.is_some()),
                            "add" => {
                                if index.is_none() {
                                    values.push(first);
                                }
                                receiver
                            }
                            "delete" => {
                                if let Some(i) = index {
                                    values.remove(i);
                                }
                                V::Bool(index.is_some())
                            }
                            "clear" => {
                                values.clear();
                                V::Undefined
                            }
                            _ => bail!("Invalid guide Set method {name}"),
                        };
                        self.heap[id] = Some(Heap::Set(values));
                        Ok(result)
                    }
                    Some(Heap::Map(mut values)) => {
                        let index = values.iter().position(|(k, _)| self.equal(k, &first, true));
                        let result = match name {
                            "has" => V::Bool(index.is_some()),
                            "get" => index.map(|i| values[i].1.clone()).unwrap_or(V::Undefined),
                            "set" => {
                                let value = args.get(1).cloned().unwrap_or(V::Undefined);
                                if let Some(i) = index {
                                    values[i].1 = value;
                                } else {
                                    values.push((first, value));
                                }
                                receiver
                            }
                            "delete" => {
                                if let Some(i) = index {
                                    values.remove(i);
                                }
                                V::Bool(index.is_some())
                            }
                            "clear" => {
                                values.clear();
                                V::Undefined
                            }
                            _ => bail!("Invalid guide Map method {name}"),
                        };
                        self.heap[id] = Some(Heap::Map(values));
                        Ok(result)
                    }
                    _ => self.host_method(host, receiver, name, args, env),
                }
            }
            "clone" => {
                let value = self.json(&receiver);
                Ok(self.from_json(&value))
            }
            "angleTo" | "dist2D" => {
                let a = self.json(&receiver);
                let b = self.json(&first);
                let x = b["x"].as_f64().unwrap_or(0.) - a["x"].as_f64().unwrap_or(0.);
                let y = b["y"].as_f64().unwrap_or(0.) - a["y"].as_f64().unwrap_or(0.);
                Ok(V::Num(if name == "angleTo" {
                    y.atan2(x)
                } else {
                    x.hypot(y)
                }))
            }
            "values" => {
                let values = self.values(receiver)?;
                Ok(self.array(values))
            }
            "keys" => {
                let keys: Vec<V> = match self.node(&receiver) {
                    Some(Heap::Map(values)) => values.iter().map(|(k, _)| k.clone()).collect(),
                    Some(Heap::Set(values)) => values.clone(),
                    Some(Heap::Array(values)) => (0..values.len()).map(|i| V::Num(i as f64)).collect(),
                    _ => return self.host_method(host, receiver, name, args, env),
                };
                Ok(self.array(keys))
            }
            "entries" => {
                let pairs: Vec<(V, V)> = match self.node(&receiver) {
                    Some(Heap::Map(values)) => values.clone(),
                    Some(Heap::Set(values)) => values.iter().map(|v| (v.clone(), v.clone())).collect(),
                    Some(Heap::Array(values)) => values
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (V::Num(i as f64), v.clone()))
                        .collect(),
                    _ => return self.host_method(host, receiver, name, args, env),
                };
                let entries: Vec<V> = pairs
                    .into_iter()
                    .map(|(k, v)| self.array(vec![k, v]))
                    .collect();
                Ok(self.array(entries))
            }
            "on" => {
                if let V::Ref(id) = receiver {
                    let key = self.display(&first);
                    if let Some(table) = self.emitters.get_mut(&id) {
                        let callback = args.get(1).cloned().unwrap_or(V::Undefined);
                        table.entry(key).or_default().push(callback);
                        return Ok(receiver);
                    }
                }
                self.host_method(host, receiver, name, args, env)
            }
            "emit" => {
                if let V::Ref(id) = receiver {
                    if self.emitters.contains_key(&id) {
                        let key = self.display(&first);
                        let listeners = self
                            .emitters
                            .get(&id)
                            .and_then(|table| table.get(&key))
                            .cloned()
                            .unwrap_or_default();
                        let had = !listeners.is_empty();
                        let emit_args: Vec<V> = args.into_iter().skip(1).collect();
                        for listener in listeners {
                            self.invoke_this(host, listener, receiver.clone(), emit_args.clone(), env)?;
                        }
                        return Ok(V::Bool(had));
                    }
                }
                self.host_method(host, receiver, name, args, env)
            }
            "removeAllListeners" => {
                if let V::Ref(id) = receiver {
                    let key = (!first.undefined()).then(|| self.display(&first));
                    if let Some(table) = self.emitters.get_mut(&id) {
                        if let Some(key) = key {
                            table.shift_remove(&key);
                        } else {
                            table.clear();
                        }
                        return Ok(receiver);
                    }
                }
                self.host_method(host, receiver, name, args, env)
            }
            _ => self.host_method(host, receiver, name, args, env),
        }
    }
    pub fn require_module(&mut self, host: &mut Host<'_>, name: &str) -> Result<V> {
        if let Some(value) = self.modules.get(name) {
            return Ok(value.clone());
        }
        let (_, entry, _) = compiled::MODULES
            .iter()
            .find(|(id, _, _)| *id == name)
            .context(format!("Unknown compiled guide module {name}"))?;
        let env = self.child(self.global);
        self.declare(env, "__file", V::text(name));
        let exports = self.object(IndexMap::new());
        let module = self.object(IndexMap::from([
            ("exports".into(), exports.clone()),
            ("parent".into(), V::host("module.parent")),
        ]));
        self.declare(env, "module", module.clone());
        self.declare(env, "exports", exports);
        compiled::invoke(self, host, *entry, env, &[])?;
        let exports = self.own(&module, "exports");
        self.modules.insert(name.into(), exports.clone());
        Ok(exports)
    }
    pub fn collect(&mut self) {
        self.allocations_since_collect=0;self.force_collect=false;
        let mut roots = vec![
            V::Ref(self.global),
            self.rules.clone(),
            self.last_entity.clone(),
        ];
        roots.extend(self.modules.values().cloned());
        self.core.roots(&mut roots);
        let mut marked = HashSet::new();
        while let Some(value) = roots.pop() {
            match value {
                V::Ref(id) => {
                    if !marked.insert(id) {
                        continue;
                    }
                    if let Some(table) = self.emitters.get(&id) {
                        for list in table.values() {
                            roots.extend(list.iter().cloned());
                        }
                    }
                    if let Some((getters, setters)) = self.accessors.get(&id) {
                        roots.extend(getters.values().cloned());
                        roots.extend(setters.values().cloned());
                    }
                    match self.heap.get(id).and_then(Option::as_ref) {
                        Some(Heap::Object(values)) => roots.extend(values.values().cloned()),
                        Some(Heap::Array(values) | Heap::Set(values)) => {
                            roots.extend(values.iter().cloned())
                        }
                        Some(Heap::Map(values)) => {
                            for (k, v) in values {
                                roots.push(k.clone());
                                roots.push(v.clone());
                            }
                        }
                        Some(Heap::Env { parent, values }) => {
                            if let Some(parent) = parent {
                                roots.push(V::Ref(*parent));
                            }
                            roots.extend(values.values().cloned());
                        }
                        Some(Heap::Bound { function, args, this }) => {
                            roots.push(function.clone());
                            roots.extend(args.iter().cloned());
                            roots.extend(this.iter().cloned());
                        }
                        None => {}
                    }
                }
                V::Function(_, env) => roots.push(V::Ref(env)),
                V::Class(class) => {
                    roots.push(V::Ref(class.parent));
                    if let Some(super_class) = &class.super_class {
                        roots.push(super_class.clone());
                    }
                }
                V::Method(method) => roots.push(method.0.clone()),
                _ => {}
            }
        }
        self.emitters.retain(|id, _| marked.contains(id));
        self.accessors.retain(|id, _| marked.contains(id));
        for (id, node) in self.heap.iter_mut().enumerate() {
            if node.is_some() && !marked.contains(&id) {
                *node = None;
                self.free.push(id);
            }
        }
    }
    #[cfg(any(test,feature="memory-profile"))]
    pub fn arena_live(&self) -> usize {
        self.heap.len() - self.free.len()
    }
    #[cfg(feature = "memory-profile")]
    pub fn arena_allocation(&self) -> (usize, usize, crate::memory_profile::ByteEstimate) {
        use crate::memory_profile::{hash_storage, index_storage, json_heap, ByteEstimate};
        use std::mem::size_of;
        let mut bytes = ByteEstimate::exact(
            self.heap.capacity() * size_of::<Option<Heap>>()
                + self.free.capacity() * size_of::<usize>()
                + hash_storage::<usize, Arc<Value>>(self.constants.capacity()),
        );
        for node in self.heap.iter().flatten() {
            let reserved = match node {
                Heap::Object(values) | Heap::Env { values, .. } => {
                    index_storage::<String, V>(values.capacity())
                        + values.keys().map(String::capacity).sum::<usize>()
                }
                Heap::Array(values) | Heap::Set(values) | Heap::Bound { args: values, .. } => {
                    values.capacity() * size_of::<V>()
                }
                Heap::Map(values) => values.capacity() * size_of::<(V, V)>(),
            };
            bytes.add(ByteEstimate::exact(reserved));
        }
        for value in self.constants.values() {
            bytes.add(ByteEstimate::exact(16 + size_of::<Value>()));
            bytes.add(json_heap(value));
        }
        (self.heap.capacity(), self.free.capacity(), bytes)
    }
    pub fn collect_if_needed(&mut self){if self.force_collect||self.allocations_since_collect>=4096{self.collect();}}
    pub fn release_zone_cache(&mut self){self.constants.clear();self.constants.shrink_to_fit();self.force_collect=true;}

    fn flatten_array(&self, values: Vec<V>, depth: usize, out: &mut Vec<V>) {
        for v in values {
            if depth > 0 {
                if let Some(Heap::Array(inner)) = self.node(&v) {
                    self.flatten_array(inner.clone(), depth - 1, out);
                    continue;
                }
            }
            out.push(v);
        }
    }
    fn merge_sort(
        &mut self,
        host: &mut Host<'_>,
        items: Vec<V>,
        compare: &V,
        env: usize,
    ) -> Result<Vec<V>> {
        if items.len() <= 1 {
            return Ok(items);
        }
        let mid = items.len() / 2;
        let right_in = items[mid..].to_vec();
        let left = self.merge_sort(host, items[..mid].to_vec(), compare, env)?;
        let right = self.merge_sort(host, right_in, compare, env)?;
        let mut out = Vec::with_capacity(left.len() + right.len());
        let (mut i, mut j) = (0, 0);
        while i < left.len() && j < right.len() {
            let take_right = if compare.undefined() {
                self.display(&right[j]) < self.display(&left[i])
            } else {
                self.call(
                    host,
                    compare.clone(),
                    vec![left[i].clone(), right[j].clone()],
                    env,
                )?
                .number()
                    > 0.0
            };
            if take_right {
                out.push(right[j].clone());
                j += 1;
            } else {
                out.push(left[i].clone());
                i += 1;
            }
        }
        out.extend_from_slice(&left[i..]);
        out.extend_from_slice(&right[j..]);
        Ok(out)
    }
    pub fn allocate(&mut self,node:Heap)->V{V::Ref(self.alloc(node))}
    pub fn error_value(&mut self,message:&str)->V{self.from_json(&json!({"message":message}))}
    pub fn clone_object(&mut self,value:V)->Result<V>{let parts=self.keys_values(value.clone())?.into_iter().map(|key|{let next=self.own(&value,&key.string());(key.string(),next)}).collect();Ok(self.object(parts))}
    pub fn is_function(&self,value:&V)->bool{matches!(value,V::Function(..)|V::Class(_)|V::Method(_))||matches!(self.node(value),Some(Heap::Bound{..}))}
    pub fn clear_map(&mut self,value:V)->Result<()>{let V::Ref(id)=value else{bail!("Expected guide map")};match self.heap[id].as_mut(){Some(Heap::Map(values))=>values.clear(),Some(Heap::Set(values))=>values.clear(),_=>bail!("Expected guide map")};Ok(())}
    pub fn map_put(&mut self,map:V,key:V,value:V)->Result<()>{let V::Ref(id)=map else{bail!("Expected guide map")};let index=match self.heap[id].as_ref(){Some(Heap::Map(values))=>values.iter().position(|(k,_)|self.equal(k,&key,true)),_=>bail!("Expected guide map")};if let Some(Heap::Map(values))=&mut self.heap[id]{if let Some(index)=index{values[index].1=value;}else{values.push((key,value));}}Ok(())}
    fn exec_message(&mut self, pattern: &str, text: &str) -> Result<V> {
        let prefixes: &[&str] = match pattern {
            "@(monsterBehavior|dungeon):(\\d+)" => &["monsterBehavior", "dungeon"],
            "@dungeon:(\\d+)" => &["dungeon"],
            _ => bail!("Unsupported guide RegExp.exec pattern {pattern}"),
        };
        let capture_prefix = prefixes.len() > 1;
        for (start, _) in text.match_indices('@') {
            let after_at = &text[start + 1..];
            for &prefix in prefixes {
                let Some(rest) = after_at.strip_prefix(prefix) else {
                    continue;
                };
                let Some(after_colon) = rest.strip_prefix(':') else {
                    continue;
                };
                let digits_len = after_colon
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                if digits_len == 0 {
                    continue;
                }
                let digits = &after_colon[..digits_len];
                let full_end = start + 1 + prefix.len() + 1 + digits_len;
                let full = &text[start..full_end];
                let groups = if capture_prefix {
                    vec![V::text(full), V::text(prefix), V::text(digits)]
                } else {
                    vec![V::text(full), V::text(digits)]
                };
                return Ok(self.array(groups));
            }
        }
        Ok(V::Null)
    }
    fn replace(&mut self,host:&mut Host<'_>,receiver:V,pattern:V,replacement:V,env:usize)->Result<V>{
        let text=self.display(&receiver);let (pattern,flags)=match pattern{V::Regex(p,f)=>(p.to_string(),f.to_string()),v=>(self.display(&v),String::new())};
        let mut matches:Vec<(usize,usize,String)>=vec![];
        match pattern.as_str(){
            "\\[c=([^\\]]+)\\]"=>{let mut cursor=0;while let Some(offset)=text[cursor..].find("[c="){let start=cursor+offset;let Some(end)=text[start+3..].find(']')else{break;};let end=start+3+end;if end>start+3{matches.push((start,end+1,text[start+3..end].into()));}cursor=end+1;}},
            "\\[/c\\]"=>{for(start,_)in text.match_indices("[/c]"){matches.push((start,start+4,String::new()));}},
            "<\\/?[^>]+>"=>{let mut cursor=0;while let Some(offset)=text[cursor..].find('<'){let start=cursor+offset;let Some(end)=text[start..].find('>')else{break;};let end=start+end;if end>start+1{matches.push((start,end+1,String::new()));}cursor=end+1;}},
            "[&<>\"']"=>{for(start,c)in text.char_indices(){if "&<>\"'".contains(c){matches.push((start,start+c.len_utf8(),String::new()));}}},
            "msg$"=>{if text.ends_with("msg"){matches.push((text.len()-3,text.len(),String::new()));}},
            _=>{if let Some(start)=text.find(&pattern){matches.push((start,start+pattern.len(),String::new()));}},
        }
        if !flags.contains('g')&&matches.len()>1{matches.truncate(1);}
        let mut result=String::new();let mut cursor=0;for(start,end,capture)in matches{result.push_str(&text[cursor..start]);if self.is_function(&replacement){let value=self.call(host,replacement.clone(),vec![V::text(&text[start..end]),V::text(&capture),V::Num(start as f64),V::text(&text)],env)?;result.push_str(&self.display(&value));}else{result.push_str(&self.display(&replacement).replace("$1",&capture).replace("$&",&text[start..end]));}cursor=end;}result.push_str(&text[cursor..]);Ok(V::text(result))
    }
}
fn to_i32(n: f64) -> i32 {
    if !n.is_finite() {
        0
    } else {
        n.trunc().rem_euclid(4294967296.) as u32 as i32
    }
}
