//! How the interface writes a moment in the past (DESIGN.md §8, *Thread
//! row*): history rows and thread rows write it the same way.

use chrono::{Datelike, Local, TimeZone};
use gpui::SharedString;

/// `milliseconds` since the Unix epoch in local time: `14:05` today, `Mon`
/// within the week, `3 Dec` before.
pub fn when(milliseconds: u64) -> SharedString {
    let Some(then) = i64::try_from(milliseconds)
        .ok()
        .and_then(|milliseconds| Local.timestamp_millis_opt(milliseconds).single())
    else {
        return SharedString::default();
    };
    let today = Local::now().date_naive();
    let day = then.date_naive();
    let words = if day == today {
        then.format("%H:%M").to_string()
    } else if (today - day).num_days() < 7 {
        then.format("%a").to_string()
    } else {
        format!("{} {}", day.day(), then.format("%b"))
    };
    words.into()
}
