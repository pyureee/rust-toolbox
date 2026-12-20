//! Lazy, owned SAPI worker. No PowerShell, CLR, or child processes.
use crossbeam_channel::{bounded, Receiver, Sender};
use serde_json::{json, Value};
use std::{sync::Mutex, thread::JoinHandle, time::Duration};
enum Request {
    Say(String, Value, String),
    Clear,
    Voices(String, Sender<Value>),
    Stop,
}
struct Worker {
    tx: Sender<Request>,
    join: Option<JoinHandle<()>>,
}
pub(super) struct Speech {
    allow_audio: bool,
    worker: Mutex<Option<Worker>>,
}
impl Speech {
    pub fn new(allow_audio: bool) -> Self {
        Self {
            allow_audio,
            worker: Mutex::new(None),
        }
    }
    fn sender(&self) -> Option<Sender<Request>> {
        let mut worker = self.worker.lock().ok()?;
        if worker.is_none() {
            let (tx, rx) = bounded(64);
            let allow = self.allow_audio;
            let join = std::thread::Builder::new()
                .name("native-guide-speech".into())
                .spawn(move || run(rx, allow))
                .ok()?;
            *worker = Some(Worker {
                tx,
                join: Some(join),
            });
        }
        Some(worker.as_ref()?.tx.clone())
    }
    pub fn say(&self, text: &str, settings: &Value, language: &str) {
        if !self.allow_audio {
            return;
        }
        if let Some(tx) = self.sender() {
            let _ = tx.try_send(Request::Say(
                format_voice(text),
                settings.clone(),
                language.into(),
            ));
        }
    }
    pub fn clear(&self) {
        if let Ok(worker) = self.worker.lock() {
            if let Some(worker) = &*worker {
                let _ = worker.tx.try_send(Request::Clear);
            }
        }
    }
    pub fn voices(&self, language: &str) -> Value {
        if !self.allow_audio {
            return json!({"male":false,"female":false});
        }
        let (tx, rx) = bounded(1);
        if let Some(worker) = self.sender() {
            if worker.send(Request::Voices(language.into(), tx)).is_ok() {
                return rx
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap_or(json!({"male":false,"female":false}));
            }
        }
        json!({"male":false,"female":false})
    }
}
impl Drop for Speech {
    fn drop(&mut self) {
        if let Ok(worker) = self.worker.get_mut() {
            if let Some(mut worker) = worker.take() {
                let _ = worker.tx.send(Request::Stop);
                if let Some(join) = worker.join.take() {
                    let _ = join.join();
                }
            }
        }
    }
}
fn format_voice(text: &str) -> String {
    let mut text = text.to_lowercase();
    for (from, to) in [
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#039;", "'"),
    ] {
        text = text.replace(from, to);
    }
    for key in ["<-", "->", "<", ">"] {
        text = text.replace(key, " ");
    }
    text
}
#[cfg(windows)]
fn run(rx: Receiver<Request>, allow: bool) {
    use windows::{
        core::{w, PCWSTR},
        Win32::{Globalization::LCIDToLocaleName, Media::Speech::*, System::Com::*},
    };
    unsafe fn string(key: &ISpDataKey, name: PCWSTR) -> String {
        use windows::Win32::System::Com::CoTaskMemFree;
        match key.GetStringValue(name) {
            Ok(value) => {
                let result = value.to_string().unwrap_or_default();
                CoTaskMemFree(Some(value.0.cast()));
                result
            }
            Err(_) => String::new(),
        }
    }
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return;
        }
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        let _com = Com;
        let Ok(voice): Result<ISpVoice, _> = CoCreateInstance(&SpVoice, None, CLSCTX_ALL) else {
            return;
        };
        let mut voices: Vec<(String, String, String, ISpObjectToken)> = vec![];
        if let Ok(category) =
            CoCreateInstance::<_, ISpObjectTokenCategory>(&SpObjectTokenCategory, None, CLSCTX_ALL)
        {
            if category.SetId(SPCAT_VOICES, false).is_ok() {
                if let Ok(tokens) = category.EnumTokens(PCWSTR::null(), PCWSTR::null()) {
                    let mut count = 0;
                    let _ = tokens.GetCount(&mut count);
                    for index in 0..count {
                        if let Ok(token) = tokens.Item(index) {
                            if let Ok(attributes) = token.OpenKey(w!("Attributes")) {
                                let gender = string(&attributes, w!("Gender")).to_lowercase();
                                let language = string(&attributes, w!("Language"));
                                let lcid = u32::from_str_radix(
                                    language.split(';').next().unwrap_or("409"),
                                    16,
                                )
                                .unwrap_or(0x409);
                                let mut locale = [0u16; 85];
                                let size = LCIDToLocaleName(lcid, Some(&mut locale), 0);
                                let culture = if size > 0 {
                                    String::from_utf16_lossy(&locale[..size as usize - 1])
                                } else {
                                    "en-US".into()
                                };
                                let name = string(&token, PCWSTR::null());
                                voices.push((gender, culture, name, token));
                            }
                        }
                    }
                }
            }
        }
        let select = |language: &str| {
            let culture = super::system_culture();
            let exact = language == culture.split('-').next().unwrap_or("en");
            let mut male = None;
            let mut female = None;
            for (index, (gender, voice_culture, _, _)) in voices.iter().enumerate() {
                if if exact {
                    voice_culture.eq_ignore_ascii_case(&culture)
                } else {
                    voice_culture
                        .split('-')
                        .next()
                        .is_some_and(|v| v.eq_ignore_ascii_case(language))
                } {
                    if gender == "male" {
                        male = Some(index);
                    }
                    if gender == "female" {
                        female = Some(index);
                    }
                }
            }
            (male, female)
        };
        while let Ok(request) = rx.recv() {
            match request {
                Request::Say(text, settings, language) if allow => {
                    let (male, female) = select(&language);
                    let male_first = settings["gender"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case("male"));
                    let chosen = if male_first {
                        male.or(female)
                    } else {
                        female.or(male)
                    };
                    if let Some(index) = chosen {
                        let _ = voice.SetVoice(&voices[index].3);
                    }
                    let rate = settings["rate"]
                        .as_i64()
                        .filter(|v| *v != 0)
                        .unwrap_or(1)
                        .clamp(-10, 10) as i32;
                    let volume = settings["volume"]
                        .as_u64()
                        .filter(|v| *v != 0)
                        .unwrap_or(100)
                        .min(100) as u16;
                    let _ = voice.SetRate(rate);
                    let _ = voice.SetVolume(volume);
                    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                    let _ = voice.Speak(
                        PCWSTR(text.as_ptr()),
                        SPF_ASYNC.0 as u32 | SPF_PURGEBEFORESPEAK.0 as u32,
                        None,
                    );
                }
                Request::Voices(language, reply) => {
                    let (male, female) = select(&language);
                    let _=reply.send(json!({"male":male.map(|i|json!(voices[i].2)).unwrap_or(json!(false)),"female":female.map(|i|json!(voices[i].2)).unwrap_or(json!(false))}));
                }
                Request::Clear => {
                    let _ = voice.Speak(
                        PCWSTR::null(),
                        SPF_ASYNC.0 as u32 | SPF_PURGEBEFORESPEAK.0 as u32,
                        None,
                    );
                }
                Request::Stop => {
                    let _ = voice.Speak(
                        PCWSTR::null(),
                        SPF_ASYNC.0 as u32 | SPF_PURGEBEFORESPEAK.0 as u32,
                        None,
                    );
                    break;
                }
                _ => {}
            }
        }
    }
}
#[cfg(not(windows))]
fn run(rx: Receiver<Request>, _: bool) {
    while let Ok(request) = rx.recv() {
        match request {
            Request::Voices(_, reply) => {
                let _ = reply.send(json!({"male":false,"female":false}));
            }
            Request::Stop => break,
            _ => {}
        }
    }
}
