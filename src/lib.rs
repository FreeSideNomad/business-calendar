#![forbid(unsafe_code)]
#![warn(missing_docs)]
//! Business-day calendars, holiday sets, joint calendars, and financial date adjustment.
#![doc = include_str!("../README.md")]

mod calculation;
mod calendar;
mod error;
mod index;
mod weekend;

pub use calculation::{BusinessDayCalculation, BusinessDayCalculator};
pub use calendar::{Calendar, HolidayDate};
pub use error::CalendarError;
pub use index::CalendarIndex;
pub use weekend::WeekendMask;

pub use jiff;
pub use jiff::civil::{Date, Weekday};
