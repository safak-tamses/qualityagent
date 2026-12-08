//! RFC 3339 zaman damgası. Şemada dil bağımsız kalması için string olarak taşınır.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Timestamp(pub String);

impl Timestamp {
    pub fn now() -> Self {
        Self::from_datetime(OffsetDateTime::now_utc())
    }

    pub fn from_datetime(dt: OffsetDateTime) -> Self {
        // Rfc3339 formatlaması yalnızca 4 haneli olmayan yıllarda başarısız olur.
        Self(dt.format(&Rfc3339).unwrap_or_else(|_| dt.unix_timestamp().to_string()))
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
}
