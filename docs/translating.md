# Translating htop-win

htop-win has English built in. Every other language is a text file in
[`lang/`](../lang) that htop-win downloads when someone picks it in
**F2 → Language**, so a translation adds almost nothing to the size of the exe.

## Improve an existing language

1. Edit `lang/<language>.json`, for example `lang/zh-Hans.json`. The names on the
   left stay as they are; the text on the right is what people see. The English
   for each name, with notes where the meaning is not obvious, is in
   [`src/i18n/en.rs`](../src/i18n/en.rs).
2. Try it. No build is needed, just an htop-win that has the Language setting:

   ```powershell
   htop --lang .\zh-Hans.json
   ```

   After you quit, htop-win lists strings that are missing or that it could not
   use. Those are shown in English.
3. Open a pull request. The build then fails with the file's new hash, which goes
   into `LANGUAGES` in [`src/i18n/pack.rs`](../src/i18n/pack.rs). A maintainer can
   do that step for you.

## Rules for the text

- Use the words Windows itself uses in your language, for example those in Task
  Manager.
- Keep `{0}`, `{1}` and so on. They are replaced by names and numbers, and may
  appear in a different order.
- Some places have little room. A letter takes one column on the screen, a Chinese,
  Japanese or Korean character two:

  | Names starting with | Used for | Columns |
  |---|---|---|
  | `key_` | function key labels | 6 at best, cut after 12 |
  | `meter_` | tags such as `Mem[` | as few as possible |
  | `col_` | process table headings | 9 at most |
  | `class_` | priority classes in the table | 6 at most |
  | `cell_` | process states in the table | 4 at most |

  Longer `col_`, `class_` and `cell_` texts are not used, and show in English.
- `key_raise_priority` is "Nice -" in English, which **raises** the priority.
  Translate what it does. `key_lower_priority` is the opposite.
- No spaces at the start or end. Break lines (`\n`) only where English does.
- In Chinese, Japanese and Korean, avoid `…`, `·`, `—`, `“` and `”`. Depending on the
  font they take one or two columns, which shifts the rest of the line.

- The help screen names tabs, columns and menu items. Write them exactly as you
  translated them.

Process and user names, key names, units (`43.6G`, `1d 11h`), the column names that
`--sort` takes, and technical error details are the same in every language.

## Add a language

1. Copy `lang/zh-Hans.json` to `lang/<tag>.json`. The tag is the
   [language code](https://en.wikipedia.org/wiki/IETF_language_tag), such as `ru` or
   `de`. Set `"language"` in the file to the same tag.
2. Add an entry to `LANGUAGES` in `src/i18n/pack.rs`, and the file to the tests
   there. If Windows uses several codes for the language, as it does for Chinese,
   map them in `Language::for_locale`.

Right-to-left languages such as Arabic and Hebrew are not supported yet. The
`"direction"` field is there for them; for now it has to be `"ltr"`.
