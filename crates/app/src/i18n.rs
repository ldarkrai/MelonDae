use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum Language {
    #[default]
    Spanish,
    English,
}

impl Language {
    pub fn status_text(self, key: &'static str, detail: &str) -> Cow<'static, str> {
        let text = self.text(key);
        if text.contains("{status}") {
            Cow::Owned(text.replace("{status}", detail))
        } else {
            Cow::Borrowed(text)
        }
    }

    pub fn text(self, key: &'static str) -> &'static str {
        let catalog = match self {
            Self::Spanish => include_str!("../../../assets/i18n/es.txt"),
            Self::English => include_str!("../../../assets/i18n/en.txt"),
        };
        catalog
            .lines()
            .find_map(|line| {
                let (id, text) = line.split_once('=')?;
                (id == key).then_some(text)
            })
            .unwrap_or(key)
    }
}
