//! Translates chat with AI or a translation site, each way with its own service. A port of
//! hyacinth's translate-chat-ai. It shares nothing with the `translate-chat` mod.
pub mod cache;
pub mod context;
pub mod detect;
#[cfg(feature = "mod")]
mod engine;
pub mod options;
pub mod providers;
#[cfg(feature = "mod")]
mod queue;
pub mod services;
pub mod text;
pub mod thinking;
pub mod translate;
pub mod web;

pub const ID: &str = "translate-chat-ai";
/// Every language with its name, as shown on the settings page.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("sq", "Albanian"), ("am", "Amharic"), ("ar", "Arabic"), ("hy", "Armenian"), ("az", "Azerbaijani"),
    ("eu", "Basque"), ("be", "Belarusian"), ("bn", "Bengali"), ("bg", "Bulgarian"), ("ca", "Catalan"),
    ("zh-Hans", "Chinese (Simplified)"), ("zh-Hant", "Chinese (Traditional)"), ("hr", "Croatian"),
    ("cs", "Czech"), ("da", "Danish"), ("nl", "Dutch"), ("en", "English"), ("et", "Estonian"),
    ("tl", "Filipino"), ("fi", "Finnish"), ("fr", "French"), ("ka", "Georgian"), ("de", "German"),
    ("el", "Greek"), ("gu", "Gujarati"), ("he", "Hebrew"), ("hi", "Hindi"), ("hu", "Hungarian"),
    ("is", "Icelandic"), ("it", "Italian"), ("ja", "Japanese"), ("kn", "Kannada"), ("ko", "Korean"),
    ("ku", "Kurdish"), ("lo", "Lao"), ("lv", "Latvian"), ("lt", "Lithuanian"), ("ms", "Malay"),
    ("ml", "Malayalam"), ("mr", "Marathi"), ("no", "Norwegian"), ("or", "Odia"), ("fa", "Persian"),
    ("pl", "Polish"), ("pt", "Portuguese"), ("pa", "Punjabi"), ("ro", "Romanian"), ("ru", "Russian"),
    ("sr", "Serbian"), ("sk", "Slovak"), ("sl", "Slovenian"), ("es", "Spanish"), ("sv", "Swedish"),
    ("ta", "Tamil"), ("te", "Telugu"), ("th", "Thai"), ("tr", "Turkish"), ("uk", "Ukrainian"),
    ("ur", "Urdu"), ("vi", "Vietnamese"), ("yo", "Yoruba"),
];
pub const AUTO: &str = "auto";
/// A language, or [`AUTO`].
pub fn is_language(code: &str) -> bool {
    code == AUTO || LANGUAGES.iter().any(|(known, _)| *known == code)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("translate-chat-ai", toolbox_plugin_translate_chat_ai, engine::install);
