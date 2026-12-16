#![forbid(unsafe_code)]
#![warn(missing_docs)]
//! Business-day calendars, holiday sets, joint calendars, financial date adjustment, and
//! recurring schedules.
#![doc = include_str!("../README.md")]

mod calculation;
mod calendar;
mod error;
mod index;
mod schedule;
mod weekend;

pub use calculation::{BusinessDayCalculation, BusinessDayCalculator};
pub use calendar::{Calendar, HolidayDate};
pub use error::CalendarError;
pub use index::CalendarIndex;
pub use schedule::{EndType, Frequency, HORIZON_YEARS, Occurrence, Schedule, horizon};
pub use weekend::WeekendMask;

pub use jiff;
pub use jiff::civil::{Date, Weekday};
