//! Error types returned by calendar construction and business-day calculations.

use std::fmt;

use jiff::civil::Date;

use crate::BusinessDayCalculation;

/// Errors returned by calendar construction and checked business-day calculations.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalendarError {
    /// Weekend bitmask has invalid upper bits set or closes all seven weekdays.
    InvalidWeekendMask(u8),
    /// Attempted to combine or aggregate zero calendars.
    EmptyAggregate,
    /// Calendar configuration has no business days in its domain.
    NoBusinessDay,
    /// No business day exists on or before the requested date.
    NoPreviousBusinessDay(Date),
    /// No business day exists on or after the requested date.
    NoNextBusinessDay(Date),
    /// Modified Following found no business day in the requested year and month.
    NoBusinessDayInMonth {
        /// Calendar year.
        year: i16,
        /// Calendar month (`1..=12`).
        month: i8,
    },
    /// A schedule that adjusts dates by this calculation was asked for dates without a calendar.
    MissingCalendar(BusinessDayCalculation),
}

impl fmt::Display for CalendarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidWeekendMask(bits) => write!(f, "invalid weekend mask: {bits:#04x}"),
            Self::EmptyAggregate => {
                write!(f, "aggregate calendar must contain at least one calendar")
            }
            Self::NoBusinessDay => write!(f, "calendar has no business days"),
            Self::NoPreviousBusinessDay(d) => {
                write!(f, "no previous business day on or before {d}")
            }
            Self::NoNextBusinessDay(d) => write!(f, "no next business day on or after {d}"),
            Self::NoBusinessDayInMonth { year, month } => {
                write!(f, "no business day in {year:04}-{month:02}")
            }
            Self::MissingCalendar(adjustment) => write!(
                f,
                "schedule uses {adjustment:?} adjustment but no calendar was provided"
            ),
        }
    }
}

impl std::error::Error for CalendarError {}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn display_formats_all_variants() {
        let d = date(2026, 2, 15);
        let cases = [
            (
                CalendarError::InvalidWeekendMask(0x80),
                "invalid weekend mask: 0x80",
            ),
            (
                CalendarError::EmptyAggregate,
                "aggregate calendar must contain at least one calendar",
            ),
            (
                CalendarError::NoBusinessDay,
                "calendar has no business days",
            ),
            (
                CalendarError::NoPreviousBusinessDay(d),
                "no previous business day on or before 2026-02-15",
            ),
            (
                CalendarError::NoNextBusinessDay(d),
                "no next business day on or after 2026-02-15",
            ),
            (
                CalendarError::NoBusinessDayInMonth {
                    year: 2026,
                    month: 2,
                },
                "no business day in 2026-02",
            ),
            (
                CalendarError::MissingCalendar(BusinessDayCalculation::NextBusinessDay),
                "schedule uses NextBusinessDay adjustment but no calendar was provided",
            ),
        ];

        for (err, expected) in cases {
            assert_eq!(err.to_string(), expected);
            let _: &dyn std::error::Error = &err;
        }
    }
}
