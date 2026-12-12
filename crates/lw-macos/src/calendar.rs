use lw_kernel::{DeadlineNotifier, Notice, PortError, WorkCalendar};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};
use time::{Date, OffsetDateTime, Weekday};
#[derive(Deserialize)]
struct Year {
    holidays: HashSet<String>,
    workdays: HashSet<String>,
}
pub struct Calendar(HashMap<String, Year>);
impl Default for Calendar {
    fn default() -> Self {
        Self::parse(include_str!("../../../config/cn-holidays.json")).expect("pinned calendar")
    }
}
fn local(ms: i64) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000).checked_add(28800)?).ok()
}
impl Calendar {
    pub fn parse(s: &str) -> Result<Self, PortError> {
        let table: HashMap<String, Year> =
            serde_json::from_str(s).map_err(|_| PortError::Rejected)?;
        for (year, y) in &table {
            if !y.holidays.is_disjoint(&y.workdays) || year.len() != 4 {
                return Err(PortError::Rejected);
            }
            for d in y.holidays.union(&y.workdays) {
                let chunks: Vec<_> = d.split('-').collect();
                if chunks.len() != 3 || chunks[0] != year || d.len() != 10 {
                    return Err(PortError::Rejected);
                }
                let m = chunks[1]
                    .parse::<u8>()
                    .ok()
                    .and_then(|n| n.try_into().ok())
                    .ok_or(PortError::Rejected)?;
                Date::from_calendar_date(
                    year.parse().map_err(|_| PortError::Rejected)?,
                    m,
                    chunks[2].parse().map_err(|_| PortError::Rejected)?,
                )
                .map_err(|_| PortError::Rejected)?;
            }
        }
        Ok(Self(table))
    }
    fn working(&self, d: Date) -> bool {
        if let Some(year) = self.0.get(&d.year().to_string()) {
            let day = d.to_string();
            if year.workdays.contains(&day) {
                return true;
            }
            if year.holidays.contains(&day) {
                return false;
            }
        }
        !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday)
    }
}
impl WorkCalendar for Calendar {
    fn previous_reminder(&self, due: i64) -> Option<i64> {
        let mut day = local(due)?.date();
        if self.working(day) {
            return None;
        }
        loop {
            day = day.previous_day()?;
            if self.working(day) {
                break;
            }
        }
        Some((day.midnight().assume_utc().unix_timestamp() + 5400) * 1000)
    }
    fn display(&self, ms: i64) -> String {
        local(ms)
            .map(|d| format!("{} {:02}:{:02}", d.date(), d.hour(), d.minute()))
            .unwrap_or_else(|| "日期超出范围".into())
    }
}
#[derive(Default)]
pub struct RecordingNotifier(pub Mutex<Vec<Notice>>);
impl DeadlineNotifier for RecordingNotifier {
    fn deliver(&self, n: &Notice) -> Result<(), PortError> {
        self.0
            .lock()
            .map_err(|_| PortError::Unavailable)?
            .push(n.clone());
        Ok(())
    }
}
#[test]
fn shanghai_natural_days_and_makeup_workdays() {
    let cal = Calendar::default();
    for (y, m, d, expected) in [
        (2026, 2, 18, "2026-02-14 09:30"),
        (2026, 10, 3, "2026-09-30 09:30"),
        (2027, 2, 8, "2027-02-04 09:30"),
        (2027, 10, 1, "2027-09-30 09:30"),
        (2026, 12, 12, "2026-12-11 09:30"),
        (2028, 1, 2, "2027-12-31 09:30"),
    ] {
        let t = Date::from_calendar_date(y, time::Month::try_from(m).unwrap(), d)
            .unwrap()
            .midnight()
            .assume_utc()
            .unix_timestamp()
            * 1000;
        assert_eq!(cal.display(cal.previous_reminder(t).unwrap()), expected);
    }
}
