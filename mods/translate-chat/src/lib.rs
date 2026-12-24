//! Translates what other people write in chat, and what you write if you want that.
#[cfg(feature = "mod")]
pub mod backend;
#[cfg(feature = "mod")]
pub mod detect;
#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "translate-chat";
/// Every language with its name, as shown on the settings page.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("af", "Afrikaans"), ("sq", "Albanian"), ("ar", "Arabic"), ("az", "Azerbaijani"),
    ("eu", "Basque"), ("be", "Belarusian"), ("bn", "Bengali"), ("bg", "Bulgarian"),
    ("ca", "Catalan"), ("zh-CN", "Chinese (Simplified)"), ("zh-TW", "Chinese (Traditional)"),
    ("hr", "Croatian"), ("cs", "Czech"), ("da", "Danish"), ("nl", "Dutch"), ("en", "English"),
    ("eo", "Esperanto"), ("et", "Estonian"), ("tl", "Filipino"), ("fi", "Finnish"),
    ("fr", "French"), ("gl", "Galician"), ("ka", "Georgian"), ("de", "German"), ("el", "Greek"),
    ("gu", "Gujarati"), ("ht", "Haitian Creole"), ("iw", "Hebrew"), ("hi", "Hindi"),
    ("hu", "Hungarian"), ("is", "Icelandic"), ("id", "Indonesian"), ("ga", "Irish"),
    ("it", "Italian"), ("ja", "Japanese"), ("kn", "Kannada"), ("ko", "Korean"), ("la", "Latin"),
    ("lv", "Latvian"), ("lt", "Lithuanian"), ("mk", "Macedonian"), ("ms", "Malay"),
    ("mt", "Maltese"), ("no", "Norwegian"), ("fa", "Persian"), ("pl", "Polish"),
    ("pt", "Portuguese"), ("ro", "Romanian"), ("ru", "Russian"), ("sr", "Serbian"),
    ("sk", "Slovak"), ("sl", "Slovenian"), ("es", "Spanish"), ("sw", "Swahili"),
    ("sv", "Swedish"), ("ta", "Tamil"), ("te", "Telugu"), ("th", "Thai"), ("tr", "Turkish"),
    ("uk", "Ukrainian"), ("ur", "Urdu"), ("vi", "Vietnamese"), ("cy", "Welsh"), ("yi", "Yiddish"),
];

#[cfg(feature = "mod")]
toolbox_plugin::export!("translate-chat", toolbox_plugin_translate_chat, engine::install);
