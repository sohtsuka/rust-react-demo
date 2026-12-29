//! Java 版と同じ書式で日時を文字列化する。
//!
//! Java 版では用途によって 3 種類の書式が使われている:
//!
//! | 用途 | Java | 例 |
//! |---|---|---|
//! | DTO の日時項目 | Jackson (`ISO_LOCAL_DATE_TIME`) | `2026-04-25T10:00:01.12` |
//! | recentEvents の先頭 | `LocalDateTime.toString()` | `2026-04-25T10:00:01.120` |
//! | ErrorResponse.timestamp | `Instant.toString()` | `2026-04-25T01:00:01.120Z` |

use serde::Serializer;
use time::{Duration, OffsetDateTime, PlainDateTime, UtcDateTime};

/// 現在のローカル日時 (`LocalDateTime.now()` 相当)。JDK 25 on Linux と同じくナノ秒精度。
pub fn now_local() -> PlainDateTime {
    let now = OffsetDateTime::now_local().ok().unwrap_or_else(OffsetDateTime::now_utc);
    PlainDateTime::new(now.date(), now.time())
}

/// 現在の UTC 日時 (`Instant.now()` 相当)。ナノ秒精度。
pub fn now_utc() -> UtcDateTime {
    UtcDateTime::now()
}

/// DB (TIMESTAMP, マイクロ秒精度) に保存する値にする。
/// PgJDBC と同じく、マイクロ秒未満を四捨五入する (sqlx は切り捨てるため、保存前にこれを通す)。
pub fn round_to_micros(value: PlainDateTime) -> PlainDateTime {
    let sub_micros = value.nanosecond() % 1_000;
    let truncated = value - Duration::nanoseconds(i64::from(sub_micros));
    if sub_micros >= 500 {
        truncated + Duration::microseconds(1)
    } else {
        truncated
    }
}

/// Jackson の `LocalDateTime` 書式 (`DateTimeFormatter.ISO_LOCAL_DATE_TIME`)。
/// 秒は常に出力し、小数部は末尾の 0 を削った最短の桁数で出力する。
pub fn format_jackson(value: &PlainDateTime) -> String {
    let mut out = format!(
        "{}T{:02}:{:02}:{:02}",
        value.date(),
        value.hour(),
        value.minute(),
        value.second()
    );
    let nanos = value.nanosecond();
    if nanos > 0 {
        let digits = format!("{nanos:09}");
        out.push('.');
        out.push_str(digits.trim_end_matches('0'));
    }
    out
}

/// `LocalDateTime.toString()` の書式。
/// 秒と小数部がともに 0 なら秒を省略し、小数部は 3 / 6 / 9 桁単位で出力する。
pub fn format_local_date_time(value: &PlainDateTime) -> String {
    let mut out = format!("{}T{:02}:{:02}", value.date(), value.hour(), value.minute());
    let seconds = value.second();
    let nanos = value.nanosecond();
    if seconds > 0 || nanos > 0 {
        out.push_str(&format!(":{seconds:02}"));
        push_fraction_in_groups_of_three(&mut out, nanos);
    }
    out
}

/// `Instant.toString()` の書式 (`DateTimeFormatter.ISO_INSTANT`)。
/// 秒は常に出力し、小数部は 3 / 6 / 9 桁単位、末尾に `Z` を付ける。
pub fn format_instant(value: &UtcDateTime) -> String {
    let mut out = format!(
        "{}T{:02}:{:02}:{:02}",
        value.date(),
        value.hour(),
        value.minute(),
        value.second()
    );
    push_fraction_in_groups_of_three(&mut out, value.nanosecond());
    out.push('Z');
    out
}

fn push_fraction_in_groups_of_three(out: &mut String, nanos: u32) {
    if nanos == 0 {
        return;
    }
    let formatted = if nanos.is_multiple_of(1_000_000) {
        format!(".{:03}", nanos / 1_000_000)
    } else if nanos.is_multiple_of(1_000) {
        format!(".{:06}", nanos / 1_000)
    } else {
        format!(".{nanos:09}")
    };
    out.push_str(&formatted);
}

/// `#[serde(serialize_with = "jackson::serialize")]` で DTO の日時項目に使う。
pub mod jackson {
    use super::*;

    pub fn serialize<S: Serializer>(value: &PlainDateTime, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format_jackson(value))
    }

    /// `Option<PlainDateTime>` 用。`None` は `null` として出力する (Jackson の既定)。
    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(value: &Option<PlainDateTime>, serializer: S) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => super::serialize(value, serializer),
                None => serializer.serialize_none(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use time::macros::date;

    use super::*;

    fn dt(h: u8, m: u8, s: u8, nanos: u32) -> PlainDateTime {
        date!(2026 - 04 - 25).with_hms_nano(h, m, s, nanos).unwrap()
    }

    #[test]
    fn jackson_format_trims_trailing_zeros_and_keeps_seconds() {
        assert_eq!(format_jackson(&dt(10, 0, 0, 0)), "2026-04-25T10:00:00");
        assert_eq!(format_jackson(&dt(10, 0, 1, 0)), "2026-04-25T10:00:01");
        assert_eq!(format_jackson(&dt(10, 0, 1, 120_000_000)), "2026-04-25T10:00:01.12");
        assert_eq!(format_jackson(&dt(10, 0, 1, 100_000_000)), "2026-04-25T10:00:01.1");
        assert_eq!(format_jackson(&dt(10, 0, 1, 123_456_000)), "2026-04-25T10:00:01.123456");
        assert_eq!(format_jackson(&dt(10, 0, 1, 1_000)), "2026-04-25T10:00:01.000001");
        assert_eq!(
            format_jackson(&dt(10, 0, 1, 123_456_789)),
            "2026-04-25T10:00:01.123456789"
        );
    }

    #[test]
    fn local_date_time_to_string_omits_zero_seconds_and_groups_fraction() {
        assert_eq!(format_local_date_time(&dt(10, 0, 0, 0)), "2026-04-25T10:00");
        assert_eq!(format_local_date_time(&dt(10, 0, 3, 0)), "2026-04-25T10:00:03");
        assert_eq!(
            format_local_date_time(&dt(10, 0, 0, 1_000)),
            "2026-04-25T10:00:00.000001"
        );
        assert_eq!(
            format_local_date_time(&dt(10, 0, 3, 120_000_000)),
            "2026-04-25T10:00:03.120"
        );
        assert_eq!(
            format_local_date_time(&dt(10, 0, 3, 123_450_000)),
            "2026-04-25T10:00:03.123450"
        );
        assert_eq!(
            format_local_date_time(&dt(10, 0, 3, 123_456_789)),
            "2026-04-25T10:00:03.123456789"
        );
    }

    #[test]
    fn instant_format_uses_groups_of_three_and_z() {
        let utc = |nanos| dt(1, 0, 0, nanos).as_utc();
        assert_eq!(format_instant(&utc(0)), "2026-04-25T01:00:00Z");
        assert_eq!(format_instant(&utc(500_000_000)), "2026-04-25T01:00:00.500Z");
        assert_eq!(format_instant(&utc(123_456_000)), "2026-04-25T01:00:00.123456Z");
        assert_eq!(format_instant(&utc(123_456_789)), "2026-04-25T01:00:00.123456789Z");
    }

    #[test]
    fn now_returns_current_time() {
        let local_before = now_local();
        let before = UtcDateTime::now();
        assert!(now_utc() >= before);
        assert!(now_local() >= local_before);
    }

    #[test]
    fn round_to_micros_rounds_half_up_like_pgjdbc() {
        assert_eq!(round_to_micros(dt(10, 0, 1, 123_456_499)), dt(10, 0, 1, 123_456_000));
        assert_eq!(round_to_micros(dt(10, 0, 1, 123_456_500)), dt(10, 0, 1, 123_457_000));
        assert_eq!(round_to_micros(dt(10, 0, 1, 999_999_999)), dt(10, 0, 2, 0));
        assert_eq!(round_to_micros(dt(10, 0, 1, 5_000)), dt(10, 0, 1, 5_000));
    }

    #[test]
    fn serde_helpers_serialize_values_and_null() {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Sample {
            #[serde(serialize_with = "jackson::serialize")]
            created_at: PlainDateTime,
            #[serde(serialize_with = "jackson::option::serialize")]
            started_at: Option<PlainDateTime>,
            #[serde(serialize_with = "jackson::option::serialize")]
            completed_at: Option<PlainDateTime>,
        }
        let json = serde_json::to_string(&Sample {
            created_at: dt(10, 0, 0, 0),
            started_at: Some(dt(10, 0, 1, 500_000_000)),
            completed_at: None,
        })
        .unwrap();
        assert_eq!(
            json,
            r#"{"createdAt":"2026-04-25T10:00:00","startedAt":"2026-04-25T10:00:01.5","completedAt":null}"#
        );
    }
}
