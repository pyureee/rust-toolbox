//! The translation services: the ones the mod knows, and the ones a user adds with an address and
//! a key. Which one translates each way is in the settings as well.
use crate::context;
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Google,
    Bilibili,
    Microsoft,
    Lara,
    Alibaba,
    Yandex,
    Doubao,
    DeepL,
    /// Everything that speaks like OpenAI.
    Ai,
}
impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Bilibili => "Index-Translate",
            Self::Microsoft => "Microsoft",
            Self::Lara => "Lara",
            Self::Alibaba => "Alibaba",
            Self::Yandex => "Yandex",
            Self::Doubao => "Doubao",
            Self::DeepL => "DeepL",
            Self::Ai => "AI",
        }
    }
    /// Whether it uses AI, which can look at earlier messages and takes longer.
    pub fn is_ai(self) -> bool {
        matches!(self, Self::Bilibili | Self::Ai)
    }
    pub fn has_models(self) -> bool {
        self.is_ai()
    }
    /// Whether it can be shown earlier messages.
    pub fn reads_context(self) -> bool {
        self.is_ai() || self == Self::DeepL
    }
}

pub const GOOGLE: &str = "google";
struct BuiltIn {
    provider: Provider,
    name: &'static str,
    url: &'static str,
    key: &'static str,
    models: &'static [&'static str],
}
const fn site(provider: Provider, name: &'static str, url: &'static str) -> BuiltIn {
    BuiltIn { provider, name, url, key: "", models: &[] }
}
const BUILT_IN: [BuiltIn; 6] = [
    BuiltIn {
        provider: Provider::Bilibili,
        name: "index-translate",
        url: "https://index-translate.bilibili.com/v1",
        key: "index",
        models: &["Index-Translate-35B-A3B", "Index-Translate-9B", "Index-Translate-2B"],
    },
    site(Provider::Microsoft, "microsoft", "https://edge.microsoft.com/translate/translatetext"),
    site(Provider::Lara, "lara", "https://webapi.laratranslate.com/translate/segmented"),
    site(Provider::Alibaba, "alibaba", "https://translate.alibaba.com"),
    site(Provider::Yandex, "yandex", "https://translate.yandex.net/api/v1/tr.json/translate"),
    site(Provider::Doubao, "doubao-web", "https://www.doubao.com"),
];
/// Whether a name belongs to a built-in service: itself, `builtin:name` or `builtin:name-2`.
fn is_name_of(name: &str, base: &str) -> bool {
    let name = name.trim().to_lowercase();
    let Some(rest) = name.strip_prefix("builtin:") else { return name == base };
    rest.strip_prefix(base).is_some_and(|end| {
        end.is_empty() || end.strip_prefix('-').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    pub name: String,
    pub provider: Provider,
    pub built_in: bool,
    pub url: String,
    pub key: String,
    pub models: Vec<String>,
    /// More values for each request to an AI, from the settings file.
    pub extra: Map<String, Value>,
}
impl Service {
    pub fn google() -> Self {
        Self { built_in: true, ..Self::custom(GOOGLE, Provider::Google) }
    }
    pub fn custom(name: &str, provider: Provider) -> Self {
        Self {
            name: name.into(),
            provider,
            built_in: false,
            url: String::new(),
            key: String::new(),
            models: vec![],
            extra: Map::new(),
        }
    }
    /// What people see: the name of a built-in one, or the one the user gave it.
    pub fn title(&self) -> &str {
        if self.built_in { self.provider.name() } else { &self.name }
    }
}
/// A service with the model to use, as it was when a message came.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub service: Service,
    pub model: String,
}
impl Pick {
    /// Who translated it, for the chat line.
    pub fn title(&self) -> &str {
        if self.model.is_empty() { self.service.title() } else { &self.model }
    }
    pub fn is_same(&self, other: &Self) -> bool {
        self.service.name == other.service.name && self.model == other.model
    }
}

/// Messages from others, your own ones, and what helps out when either fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Receive,
    Send,
    Fallback,
}
impl Way {
    pub const ALL: [Self; 3] = [Self::Receive, Self::Send, Self::Fallback];
    pub fn key(self) -> &'static str {
        match self {
            Self::Receive => "receive",
            Self::Send => "send",
            Self::Fallback => "fallback",
        }
    }
    /// Where the settings keep how much its model thinks.
    pub fn thinking_key(self) -> &'static str {
        match self {
            Self::Receive => "receiveMode",
            Self::Send => "sendMode",
            Self::Fallback => "fallbackMode",
        }
    }
    /// Where the settings keep how many earlier messages it sees, now and before it couldn't.
    pub fn context_keys(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Receive => Some(("receiveMaxMessages", "receiveSavedMaxMessages")),
            Self::Send => Some(("sendMaxMessages", "sendSavedMaxMessages")),
            Self::Fallback => None,
        }
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn models_of(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}
/// The services the user added.
pub fn custom(data: &Value) -> Vec<Service> {
    let saved = data["endpoints"].as_object().into_iter().flatten();
    saved
        .filter(|(_, saved)| !text(saved, "url").is_empty() || saved["type"] == "deepl")
        .map(|(name, saved)| {
            let provider = if saved["type"] == "deepl" { Provider::DeepL } else { Provider::Ai };
            Service {
                url: text(saved, "url").into(),
                key: text(saved, "key").into(),
                models: if provider == Provider::Ai { models_of(&saved["models"]) } else { vec![] },
                extra: saved["extraParams"].as_object().cloned().unwrap_or_default(),
                ..Service::custom(name, provider)
            }
        })
        .collect()
}
/// Every service: Google, the added ones, then the other built-in ones.
pub fn all(data: &Value) -> Vec<Service> {
    let mut services = custom(data);
    let mut taken: Vec<String> = services.iter().map(|service| service.name.to_lowercase()).collect();
    for known in &BUILT_IN {
        // An added service may already have the name. The other name stays once it was picked.
        let picked = Way::ALL.into_iter().map(|way| text(&data[way.key()], "endpoint")).find(|name| {
            is_name_of(name, known.name) && !taken.contains(&name.trim().to_lowercase())
        });
        let name = picked.map(|name| name.trim().to_lowercase()).unwrap_or_else(|| {
            let other = format!("builtin:{}", known.name);
            [known.name.to_owned(), other.clone()]
                .into_iter()
                .chain((1..).map(|n| format!("{other}-{n}")))
                .find(|name| !taken.contains(name))
                .unwrap_or(other)
        });
        taken.push(name.clone());
        services.push(Service {
            built_in: true,
            url: known.url.into(),
            key: known.key.into(),
            models: known.models.iter().map(|model| (*model).to_owned()).collect(),
            ..Service::custom(&name, known.provider)
        });
    }
    services.insert(0, Service::google());
    services
}
pub fn find(data: &Value, name: &str) -> Option<Service> {
    let name = name.trim();
    let mut services = all(data);
    let at = services.iter().position(|service| service.name == name).or_else(|| {
        services.iter().position(|service| service.built_in && service.name == name.to_lowercase())
    })?;
    Some(services.swap_remove(at))
}
/// The service for one way. One that is gone is Google.
pub fn pick(data: &Value, way: Way) -> Pick {
    let saved = &data[way.key()];
    let service = find(data, text(saved, "endpoint")).unwrap_or_else(Service::google);
    let mut model = String::new();
    if service.provider.has_models() {
        model = text(saved, "model").into();
        if model.is_empty() || service.built_in && !service.models.contains(&model) {
            model = service.models.first().cloned().unwrap_or(model);
        }
    }
    Pick { service, model }
}
/// Names as they are now, no models where there are none, and message counts that the services can use.
pub fn tidy(data: &mut Value) {
    if let Some(saved) = data["endpoints"].as_object_mut() {
        for service in saved.values_mut().filter_map(Value::as_object_mut) {
            // An older version kept the fetched list.
            service.shift_remove("remoteModels");
        }
    } else {
        data["endpoints"] = json!({});
    }
    let services = all(data);
    for way in Way::ALL {
        let saved = &data[way.key()];
        let (name, model) = (text(saved, "endpoint").trim().to_owned(), text(saved, "model").to_owned());
        let lower = name.to_lowercase();
        let service = [&name, &lower]
            .into_iter()
            .find_map(|name| services.iter().find(|service| service.name == *name))
            .or_else(|| services.iter().find(|service| service.name.to_lowercase() == lower))
            .or_else(|| {
                let base = BUILT_IN.iter().find(|known| is_name_of(&name, known.name))?;
                services.iter().find(|service| service.built_in && service.provider == base.provider)
            });
        let (name, model) = match service {
            Some(service) if !service.provider.has_models() => (service.name.clone(), String::new()),
            Some(service) if service.built_in && !service.models.contains(&model) => {
                (service.name.clone(), service.models.first().cloned().unwrap_or_default())
            }
            Some(service) => (service.name.clone(), model),
            None if name.is_empty() => (GOOGLE.into(), model),
            None => (name, model),
        };
        data[way.key()] = json!({"endpoint":name,"model":model});
    }
    tidy_context(data, &[Way::Receive, Way::Send]);
}
/// A way whose service can't look at earlier messages has 0 of them, and remembers how many it had.
pub fn tidy_context(data: &mut Value, ways: &[Way]) {
    for way in ways {
        let Some((now, before)) = way.context_keys() else { continue };
        let reads = find(data, text(&data[way.key()], "endpoint")).is_some_and(|service| service.provider.reads_context());
        if !data["context"].is_object() {
            data["context"] = json!({});
        }
        let context = data["context"].as_object_mut().expect("It is an object");
        let count = context::count(context.get(now).unwrap_or(&Value::Null));
        let saved = context.shift_remove(before).and_then(|saved| context::saved_count(&saved));
        if reads {
            context.insert(now.into(), saved.unwrap_or(count).into());
        } else {
            context.insert(now.into(), 0.into());
            context.insert(before.into(), saved.unwrap_or(count).into());
        }
    }
}

/// Why a change was not made: a text of the mod and what goes into its blanks.
pub type Refused = (&'static str, Vec<String>);
fn no(key: &'static str, name: &str) -> Refused {
    (key, vec![name.into()])
}
fn address(url: &str, provider: Provider) -> Result<String, Refused> {
    let url = url.trim();
    if url.is_empty() {
        return Err(no("endpointUrlRequired", ""));
    }
    let parsed = reqwest::Url::parse(url).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
    let bad = no("invalidEndpointUrl", "");
    if provider == Provider::DeepL {
        return deepl_address(url).ok_or(bad);
    }
    parsed.ok_or(bad)?;
    let url = url.trim_end_matches('/');
    Ok(url.strip_suffix("/chat/completions").unwrap_or(url).to_owned())
}
/// Keys for DeepL only ever go to DeepL.
pub fn deepl_address(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url.trim()).ok()?;
    let known = url.scheme() == "https"
        && matches!(url.host_str(), Some("api.deepl.com" | "api-free.deepl.com"))
        && url.port().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    known.then(|| url.origin().ascii_serialization())
}
fn own<'a>(data: &'a mut Value, name: &str) -> Result<(String, &'a mut Value), Refused> {
    let service = find(data, name).ok_or_else(|| no("endpointNotFound", name))?;
    if service.built_in {
        return Err(no("builtinEndpointReadOnly", name));
    }
    let saved = &mut data["endpoints"][&service.name];
    Ok((service.name, saved))
}
/// Adds a service and returns its name.
pub fn add(data: &mut Value, name: &str, url: &str, key: &str, provider: Provider) -> Result<String, Refused> {
    let name = name.trim();
    if name.is_empty() {
        return Err(no("endpointNameRequired", ""));
    }
    let url = address(url, provider)?;
    if key.trim().is_empty() {
        return Err(no("endpointKeyRequired", ""));
    }
    if name.eq_ignore_ascii_case(GOOGLE) {
        return Err(no("endpointNameReserved", name));
    }
    if BUILT_IN.iter().any(|known| is_name_of(name, known.name)) {
        return Err(no("builtinEndpointReadOnly", name));
    }
    if find(data, name).is_some() {
        return Err(no("endpointExists", name));
    }
    let mut saved = json!({"url":url,"key":key.trim(),"models":[],"extraParams":{}});
    if provider == Provider::DeepL {
        saved["type"] = "deepl".into();
    }
    data["endpoints"][name] = saved;
    Ok(name.into())
}
/// Changes the address or the key of an added service.
pub fn update(data: &mut Value, name: &str, url: Option<&str>, key: Option<&str>) -> Result<(), Refused> {
    let (_, saved) = own(data, name)?;
    let provider = if saved["type"] == "deepl" { Provider::DeepL } else { Provider::Ai };
    let url = url.map(|url| address(url, provider)).transpose()?;
    if key.is_some_and(|key| key.trim().is_empty()) {
        return Err(no("endpointKeyRequired", ""));
    }
    if let Some(url) = url {
        saved["url"] = url.into();
    }
    if let Some(key) = key {
        saved["key"] = key.trim().into();
    }
    Ok(())
}
/// Every way that used it goes back to Google.
pub fn remove(data: &mut Value, name: &str) -> Result<(), Refused> {
    let (name, _) = own(data, name)?;
    let ways: Vec<Way> = Way::ALL.into_iter().filter(|way| text(&data[way.key()], "endpoint") == name).collect();
    for way in &ways {
        data[way.key()] = json!({"endpoint":GOOGLE,"model":""});
    }
    if let Some(saved) = data["endpoints"].as_object_mut() {
        saved.shift_remove(&name);
    }
    tidy_context(data, &ways);
    Ok(())
}
/// Lets a service translate one way. Without a model it keeps the one it has, or takes the first.
pub fn choose(data: &mut Value, way: Way, name: &str, model: &str) -> Result<(), Refused> {
    let service = find(data, name).ok_or_else(|| no("endpointNotFound", name))?;
    let model = model.trim();
    let mut next = String::new();
    if !service.provider.has_models() {
        if !model.is_empty() {
            return Err(no("builtinEndpointNoModels", name));
        }
    } else if !model.is_empty() {
        if service.built_in && !service.models.iter().any(|known| known == model) {
            return Err(no("modelNotFound", model));
        }
        next = model.into();
    } else {
        let saved = &data[way.key()];
        let kept = text(saved, "model");
        let keeps = service.name == text(saved, "endpoint")
            && !kept.is_empty()
            && (!service.built_in || service.models.iter().any(|known| known == kept));
        next = if keeps { kept.into() } else { service.models.first().cloned().unwrap_or(next) };
    }
    data[way.key()] = json!({"endpoint":service.name,"model":next});
    tidy_context(data, &[way]);
    Ok(())
}
/// Names in the order they came, each once.
pub fn model_list<'a>(models: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut list: Vec<String> = vec![];
    for model in models.into_iter().map(str::trim).filter(|model| !model.is_empty()) {
        if !list.iter().any(|known| known == model) {
            list.push(model.into());
        }
    }
    list
}
/// Sets the models of an added service. A way whose model is gone takes the first one.
pub fn set_models(data: &mut Value, name: &str, models: &[String]) -> Result<(), Refused> {
    let service = find(data, name).ok_or_else(|| no("endpointNotFound", name))?;
    if !service.provider.has_models() {
        return Err(no("builtinEndpointNoModels", name));
    }
    let (name, saved) = own(data, name)?;
    let models = model_list(models.iter().map(String::as_str));
    saved["models"] = json!(models);
    let first = models.first().cloned().unwrap_or_default();
    for way in Way::ALL {
        let picked = &mut data[way.key()];
        let model = text(picked, "model");
        let gone = service.models.iter().any(|known| known == model) && !models.iter().any(|known| known == model);
        if picked["endpoint"] == name.as_str() && (model.is_empty() || gone) {
            picked["model"] = first.clone().into();
        }
    }
    Ok(())
}
pub fn add_model(data: &mut Value, name: &str, model: &str) -> Result<(), Refused> {
    if model.trim().is_empty() {
        return Err(no("modelNameRequired", ""));
    }
    let mut models = find(data, name).ok_or_else(|| no("endpointNotFound", name))?.models;
    models.push(model.trim().into());
    set_models(data, name, &models)
}
pub fn remove_model(data: &mut Value, name: &str, model: &str) -> Result<(), Refused> {
    let mut models = find(data, name).ok_or_else(|| no("endpointNotFound", name))?.models;
    let at = models.iter().position(|known| known == model.trim()).ok_or_else(|| no("modelNotFound", model))?;
    models.remove(at);
    set_models(data, name, &models)
}
/// A key as the page shows it.
pub fn masked(key: &str) -> String {
    let letters: Vec<char> = key.trim().chars().collect();
    match letters.len() {
        0 => String::new(),
        1..=8 => "••••••••".into(),
        n => format!("{}••••••••{}", letters[..3].iter().collect::<String>(), letters[n - 4..].iter().collect::<String>()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::defaults;

    fn with(name: &str, models: &[&str]) -> Value {
        let mut data = defaults();
        add(&mut data, name, "https://api.example.com/v1/chat/completions/", " key-123456 ", Provider::Ai).unwrap();
        let models: Vec<String> = models.iter().map(|model| (*model).to_owned()).collect();
        set_models(&mut data, name, &models).unwrap();
        data
    }
    #[test]
    fn services_are_checked_when_added() {
        let mut data = with("Mine", &[]);
        assert_eq!(data["endpoints"]["Mine"], json!({"url":"https://api.example.com/v1","key":"key-123456","models":[],"extraParams":{}}));
        for (name, url, key, why) in [
            (" ", "https://a.b", "k", "endpointNameRequired"),
            ("a", "", "k", "endpointUrlRequired"),
            ("a", "nothing", "k", "invalidEndpointUrl"),
            ("a", "https://a.b", " ", "endpointKeyRequired"),
            ("Google", "https://a.b", "k", "endpointNameReserved"),
            ("LARA", "https://a.b", "k", "builtinEndpointReadOnly"),
            ("builtin:yandex-3", "https://a.b", "k", "builtinEndpointReadOnly"),
            ("Mine", "https://a.b", "k", "endpointExists"),
        ] {
            assert_eq!(add(&mut data, name, url, key, Provider::Ai).unwrap_err().0, why, "{name}");
        }
        for url in ["https://evil.example", "http://api.deepl.com", "https://api.deepl.com/x", "https://api.deepl.com.evil.example"] {
            assert_eq!(add(&mut data, "d", url, "k", Provider::DeepL).unwrap_err().0, "invalidEndpointUrl", "{url}");
        }
        add(&mut data, "d", "https://API-FREE.deepl.com:443/", "k", Provider::DeepL).unwrap();
        assert_eq!(data["endpoints"]["d"]["url"], "https://api-free.deepl.com");
        assert_eq!(set_models(&mut data, "d", &[]).unwrap_err().0, "builtinEndpointNoModels");
        assert_eq!(set_models(&mut data, "index-translate", &[]).unwrap_err().0, "builtinEndpointReadOnly");
        update(&mut data, "Mine", None, Some(" new ")).unwrap();
        assert_eq!(data["endpoints"]["Mine"]["key"], "new");
        assert_eq!(update(&mut data, "Mine", None, Some(" ")).unwrap_err().0, "endpointKeyRequired");
    }
    #[test]
    fn a_way_follows_its_models() {
        let mut data = with("Mine", &["a", "b", "a", " "]);
        assert_eq!(data["endpoints"]["Mine"]["models"], json!(["a", "b"]));
        choose(&mut data, Way::Receive, "Mine", "").unwrap();
        assert_eq!(pick(&data, Way::Receive).model, "a");
        choose(&mut data, Way::Receive, "Mine", "b").unwrap();
        // Picking the same service again keeps the model.
        choose(&mut data, Way::Receive, "Mine", "").unwrap();
        assert_eq!(data["receive"], json!({"endpoint":"Mine","model":"b"}));
        remove_model(&mut data, "Mine", "b").unwrap();
        assert_eq!(data["receive"]["model"], "a");
        remove_model(&mut data, "Mine", "a").unwrap();
        assert_eq!(data["receive"]["model"], "");
        add_model(&mut data, "Mine", "c").unwrap();
        assert_eq!(data["receive"]["model"], "c");
        remove(&mut data, "Mine").unwrap();
        assert_eq!(data["receive"], json!({"endpoint":"google","model":""}));
    }
    #[test]
    fn message_counts_come_back_with_a_service_that_can_use_them() {
        let mut data = with("Mine", &["a"]);
        choose(&mut data, Way::Send, "Mine", "").unwrap();
        data["context"]["sendMaxMessages"] = 10.into();
        choose(&mut data, Way::Send, "yandex", "").unwrap();
        assert_eq!((&data["context"]["sendMaxMessages"], &data["context"]["sendSavedMaxMessages"]), (&json!(0), &json!(10)));
        choose(&mut data, Way::Send, "google", "").unwrap();
        choose(&mut data, Way::Send, "index-translate", "").unwrap();
        assert_eq!(data["context"]["sendMaxMessages"], 10);
        assert!(data["context"].get("sendSavedMaxMessages").is_none());
    }
    #[test]
    fn built_in_names_step_aside_for_added_ones() {
        let mut data = defaults();
        data["endpoints"] = json!({"Lara":{"url":"https://a.b"}});
        data["receive"] = json!({"endpoint":"builtin:lara","model":"x"});
        data["send"] = json!({"endpoint":" LARA ","model":""});
        data["fallback"] = json!({"endpoint":"INDEX-translate","model":"gone"});
        tidy(&mut data);
        assert_eq!(pick(&data, Way::Receive).service.provider, Provider::Lara);
        assert_eq!(data["receive"], json!({"endpoint":"builtin:lara","model":""}));
        assert_eq!(data["send"]["endpoint"], "Lara");
        assert_eq!(data["fallback"], json!({"endpoint":"index-translate","model":"Index-Translate-35B-A3B"}));
        data["send"]["endpoint"] = "gone".into();
        assert_eq!(pick(&data, Way::Send).service.provider, Provider::Google);
    }
    #[test]
    fn keys_are_masked() {
        assert_eq!(masked("sk-1234567890"), "sk-••••••••7890");
        assert_eq!(masked("12345678"), "••••••••");
        assert_eq!(masked(" "), "");
    }
}
