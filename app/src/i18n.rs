//! Çok dilli arayüz altyapısı. Metinler Türkçe yazılır; İngilizce çeviri tablosuna eklenen
//! her giriş otomatik kullanılır, eksik olan Türkçe kalır.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Tr,
    En,
}

impl Lang {
    pub fn from_code(c: &str) -> Lang {
        if c == "en" {
            Lang::En
        } else {
            Lang::Tr
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::Tr => "tr",
            Lang::En => "en",
        }
    }
    /// Türkçe metni geçerli dile çevirir.
    pub fn t(self, tr: &'static str) -> &'static str {
        match self {
            Lang::Tr => tr,
            Lang::En => EN.iter().find(|(k, _)| *k == tr).map(|(_, v)| *v).unwrap_or(tr),
        }
    }
}

/// (Türkçe, İngilizce). İngilizce desteği için bu tabloyu doldurmak yeterlidir.
pub const EN: &[(&str, &str)] = &[];
