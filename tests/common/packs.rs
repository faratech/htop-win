/// The language packs of `lang/`, in the order of `LANGUAGES`.
pub const PACKS: &[(&str, &[u8])] = &[
    ("de", include_bytes!("../../lang/de.json")),
    ("es", include_bytes!("../../lang/es.json")),
    ("fr", include_bytes!("../../lang/fr.json")),
    ("it", include_bytes!("../../lang/it.json")),
    ("ja", include_bytes!("../../lang/ja.json")),
    ("ko", include_bytes!("../../lang/ko.json")),
    ("pl", include_bytes!("../../lang/pl.json")),
    ("pt-BR", include_bytes!("../../lang/pt-BR.json")),
    ("ru", include_bytes!("../../lang/ru.json")),
    ("tr", include_bytes!("../../lang/tr.json")),
    ("zh-Hans", include_bytes!("../../lang/zh-Hans.json")),
    ("zh-Hant", include_bytes!("../../lang/zh-Hant.json")),
];
