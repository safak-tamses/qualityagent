//! RFC 3339 zaman damgası. Şemada dil bağımsız kalması için string olarak taşınır.
//!
//! Her zaman UTC ve sabit genişlikte yazılır (`2026-12-13T09:05:01.500000000Z`): depolar
//! zamanları metin olarak sıralar ve karşılaştırır. Değişken uzunluklu kesirler (`…01.5Z`,
//! `…01.51Z`, `…01Z`) metin olarak yanlış sıralanır.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use time::format_description::FormatItem;
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

const FIXED: &[FormatItem<'static>] = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z");

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Timestamp(pub String);

impl Timestamp {
    pub fn now() -> Self {
        Self::from_datetime(OffsetDateTime::now_utc())
    }

    pub fn from_datetime(dt: OffsetDateTime) -> Self {
        // Biçimlendirme yalnızca 4 haneli olmayan yıllarda başarısız olur.
        let utc = dt.to_offset(UtcOffset::UTC);
        Self(utc.format(FIXED).unwrap_or_else(|_| dt.unix_timestamp().to_string()))
    }

    /// Herhangi bir RFC 3339 zamanını sabit genişlikli UTC biçimine çevirir; çözülemezse olduğu gibi.
    pub fn normalize(s: &str) -> String {
        OffsetDateTime::parse(s, &Rfc3339).map_or_else(|_| s.to_owned(), |t| Self::from_datetime(t).0)
    }

    pub fn parse(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.0, &Rfc3339).ok()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn now_round_trips() {
        let t = Timestamp::now();
        assert!(t.parse().is_some(), "{t:?}");
    }

    #[test]
    fn fixed_width_utc_sorts_as_text() {
        let a = Timestamp::normalize("2026-12-13T12:05:01.5+03:00");
        let b = Timestamp::normalize("2026-12-13T09:05:01.51Z");
        let c = Timestamp::normalize("2026-12-13T09:05:02Z");
        assert_eq!(a, "2026-12-13T09:05:01.500000000Z");
        assert!(a < b && b < c, "{a} {b} {c}");
        assert_eq!(Timestamp::normalize("not a time"), "not a time");
    }
}
