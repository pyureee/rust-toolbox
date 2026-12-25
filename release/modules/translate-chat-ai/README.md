# Translate Chat AI

Translates TERA's chat while you play, with free translation sites or with AI.

It is a different mod from Translate Chat. You can use either one. Don't turn on both, or messages are translated twice.

## Start

1. Get it in **Get Mods**. It is on right away and uses Google, so you need no account.
2. Open its settings: click **Settings** next to it in My Mods, or type `tai` in the Toolbox chat channel.
3. Pick your language under **Chat You Read**.

**Chat You Send** is on from the start and translates what you type to English. Pick another language there, or turn it off.

## Who can translate

- **Free, no account:** Google, Microsoft, Lara, Alibaba, Yandex, Doubao, and Index-Translate (AI).
- **With your own key:** OpenAI, Gemini, DeepSeek, OpenRouter, SiliconFlow, DeepL, and every other service that works like OpenAI.

The chat you read, the chat you send and the backup can each use a different one. The backup takes over by itself when a service fails. Press **Test** to see if a service works.

To use your own key, open **Your Services**, pick the service, paste the key and press **Add**. Then pick a model and choose what to use it for.

## Good to know

- Your messages are sent to the service you choose. Keys are saved on your PC only, as plain text in this mod's settings file. Don't share that file.
- Many AI services charge for each message. The mod remembers translations, so the same message is not paid for twice.
- AI can look at earlier messages to understand short ones better. This is off until you turn it on.
- If no service can translate what you type, the message is not sent and you are told why.
- TERA's font can't show the letters of every language.

## Credits

Made by hyacinth: [translate-chat-ai](https://github.com/mods-for-me/translate-chat-ai). Rewritten in Rust for Rust Toolbox. See [LICENSE](LICENSE).
