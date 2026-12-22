//! "Chat window settings": what all chat windows share.
use super::common::*;
use crate::{theme, ui::*};
use gpui::prelude::*;
use toolbox_tcc::{chat, enums::TranslationMode, Settings, Tcc, WindowId};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, enabled) = (&t.settings, t.settings.chat_enabled());
    let number = |name, value: i32, range, set: fn(&mut Settings, i32)| number_row(name, value.into(), range, move |value, t| t.edit_settings(|s| set(s, value as i32))).enabled(enabled);
    let on = |name, value: bool, field: fn(&mut Settings) -> &mut bool| tick_row(name, value, move |on, t| t.edit_settings(|s| *field(s) = on)).enabled(enabled);
    Page {
        left: rows![
            group("General settings", rows![tick_row("Enabled", enabled, |on, t| t.edit_settings(|s| s.set_chat_enabled(on)))
                .note(&[Word::P("Completely disables this window, turning off related packet processors if possible.\n\n"),
                    Word::C(WARN, "Warning:"), Word::P(" Disabled windows will not track data in background.")])]),
            group("Actions", rows![
                to_center("Move window to center screen", enabled, |t| (0..t.settings.chat_windows_settings.len()).map(WindowId::Chat).collect()),
                action("Clear chat messages", enabled, chat::clear),
            ]),
        ],
        right: rows![group("Specific settings", rows![
            number("Max messages", s.max_messages, 0..=10_000, Settings::set_max_messages)
                .note(&[Word::P("Maximum amount of messages to store. When this amount is reached, oldest messages will start to be deleted.")]),
            number("Spam threshold", s.spam_threshold, 0..=10, |s, value| s.spam_threshold = value).note(&[
                Word::P("Amount of most recent messages to compare. If a new message's author and content match one of these, "),
                Word::P("it will be considered as spam and discarded (0 = spam filter off).")]),
            number("Scroll amount", s.chat_scroll_amount, 1..=10, |s, value| s.chat_scroll_amount = value)
                .note(&[Word::P("Sets how many messages will the chat scroll with one mouse wheel tick. It's suggested to keep this value low.")]),
            number("Font size", s.font_size, 10..=50, |s, value| s.font_size = value).note(&[Word::P("Sets the font size of the messages (15 = default).")]),
            on("Show timestamps", s.show_timestamp, |s| &mut s.show_timestamp).note(&[Word::P("Turns messages' timestamp on/off.")]),
            on("Show seconds in timestamp", s.chat_timestamp_seconds, |s| &mut s.chat_timestamp_seconds).note(&[Word::P("Shows timestamps as hh:mm:ss if on.")]),
            on("Show channel label", s.show_channel, |s| &mut s.show_channel).note(&[Word::P("Turns messages' channel label on/off.")]),
            on("Animate chat messages", s.animate_chat_messages, |s| &mut s.animate_chat_messages).note(&[Word::P("Set chat messages animation on/off.")]),
            on("Disable LFG messages sync", s.disable_lfg_chat_messages, |s| &mut s.disable_lfg_chat_messages)
                .note(&[Word::P("Avoid automatic requests of LFG listings details.")]),
            choice_row("Translation mode", s.translation_mode, TranslationMode::ALL, TranslationMode::label, |mode, t| t.edit_settings(|s| s.translation_mode = mode))
                .note_wide(300., &[
                    Word::C(theme::HP, "translate-chat mod by hsdn is required for this feature to work.\n\n"), Word::P("Decides how translated chat messages are displayed:\n\n"),
                    Word::B(theme::WHITE, " - Separated"), Word::P(": translated messages are displayed separated from the original ones (same behavior as translate-chat mod)\n\n"),
                    Word::B(theme::WHITE, " - Merged, translation first"), Word::P(": translated and original messages are merged into a single message, displaying the translated one only. "),
                    Word::P("An icon is appended at the end of the text. Hovering the icon will display the original text.\n\n"),
                    Word::B(theme::WHITE, " - Merged, original first"), Word::P(": translated and original messages are merged into a single message, displaying the original one only. "),
                    Word::P("An icon is appended at the end of the text. Hovering the icon will display the translated text."),
                ]).enabled(enabled),
        ])],
    }
}
