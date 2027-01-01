# Translating RustNVR

Every text of the interface has a key, and each language is a file of this
folder giving the text of each key:

```json
{
  "language.name": "Dansk",
  "common.cancel": "Annuller",
  "deleteEventsDialog.deleteCount": "Slet ({count})",
  "settings.backup": "Sikkerhedskopi"
}
```

- `en.json` is the reference and the only language built into the code: it
  has every key, and its English text shows whenever a language has no text
  for a key. A translation can therefore be partial and grow over time.
- `fr.json` is complete; `da.json` (Danish, by SirBlondieDK) and `pt-br.json`
  (Brazilian Portuguese, by joanatas, reviewed by
  thiagoalcav) nearly so.
- Other languages: `da.json`, `de.json`, `sv.json`, `nb.json`, `pt-br.json`…
  (the code of the language, in lowercase).
- `language.name` is the name of the language written in itself (`Dansk`,
  `Deutsch`, `Français`), on the first line: Settings → General → Language
  shows it.

Every file other than `en.json` is installed as it is, next to the
interface, in its `lang` folder (`/usr/local/share/rustnvr/web/lang/` from an
archive, `/usr/share/rustnvr/web/lang/` in the Docker image). The browser
uses its own first language when RustNVR has a file for it, English
otherwise, until another language is chosen in the settings.

The key tells where the text is used (`settings.…` is the settings page,
`common.…` is used in several places); only the text on the right is
translated.

## Translating from your browser

No tools are needed, only a GitHub account:

1. Open this folder on GitHub (`web/src/locales`).
2. If your language already has a file (for instance `da.json`), open it and
   click the pencil icon (« Edit this file »).
   Otherwise open `en.json`, copy all its content, then go back to the
   folder, choose « Add file » → « Create new file », name it with the code
   of your language (`da.json`…) and paste.
3. Replace the English texts on the right with your translation. Never
   change the keys on the left. A line you do not translate can stay in
   English or be removed: either way the English text shows.
4. Click « Commit changes », then « Propose changes »: GitHub opens a pull
   request for you. An automatic check tells within minutes whether the file
   is valid.

When new texts are added to RustNVR, they appear in `en.json` first; the
check of a pull request lists how much of each language is translated.

## Rules

- **Keep the `{name}` parts** (`{n}`, `{count}`, `{name}`…): RustNVR replaces
  them with a value. You can move them in the sentence, or leave one out
  when your language has no use for it (`{plural}`, which adds an English or
  French plural ending).
- **Plain text only**: no HTML. Quotes inside a text are written `\"`.
- **Keep it short**: buttons and labels have little room.
- The keys `homeAssistant.*` are the names of the Home Assistant entities
  (« Motion », « Cameras online »…), used by the server in the language an
  administrator chose (Settings → Interface → « Language of RustNVR »):
  keep them short, as Home Assistant shows them next to the camera name.
  `{line}` is the name of a crossing line.
- The keys `notifications.*` are the messages sent to Discord, ntfy and
  Telegram, in that same language. A few are parts of a sentence (a state
  such as « offline », or the reason of a storage failure, written after the
  path of the folder).
- Messages coming from the server (errors, logs) are not translated yet.

## Trying a translation before a new version

RustNVR also reads translation files placed next to its configuration, in a
`lang` folder: `<folder of config.toml>/lang/<code>.json` (with Docker:
`/config/lang/da.json`). Such a file wins over the one installed with the
interface for the keys it has, so it can also change a few words of the French or English texts
(`lang/fr.json` with only those keys). Choose the language in Settings →
General → Language; after changing the file, reload the page.

## For developers

The code never holds words: `t('settings.backup')`, with values as a second
argument, `t('deleteEventsDialog.deleteCount', { count })` (TypeScript refuses an unknown key).
A new text is a new key in `en.json` and `fr.json` (both required), named
`<area>.<name>`: the file or page that uses it, `common` when several do.
`npm run i18n` in `web/` removes the keys no longer used and sorts the
files; `npm run build` checks that everything is consistent.
