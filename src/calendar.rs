//! Concrete holiday calendars with configurable weekend masks.

use jiff::civil::Date;

use crate::calculation::{BusinessDayCalculation, BusinessDayCalculator, calculate_from_neighbors};
use crate::error::CalendarError;
use crate::index::CalendarIndex;
use crate::weekend::WeekendMask;

/// A named holiday date.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HolidayDate {
    /// Description, e.g. `"Good Friday"`.
    pub description: String,
    /// Date of the holiday.
    pub value: Date,
}

/// A holiday calendar with configurable weekend days.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Calendar {
    /// Calendar name.
    pub name: String,
    /// Whether this calendar is marked as default.
    pub is_default: bool,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "is_standard_weekend")
    )]
    weekends: WeekendMask,
    holidays: Vec<HolidayDate>,
}

#[cfg(feature = "serde")]
fn is_standard_weekend(w: &WeekendMask) -> bool {
    *w == WeekendMask::SATURDAY_SUNDAY
}

impl Calendar {
    /// Create a calendar with Saturday/Sunday weekends and no holidays.
    pub fn new(name: &str, is_default: bool) -> Self {
        Self {
            name: name.to_string(),
            is_default,
            weekends: WeekendMask::SATURDAY_SUNDAY,
            holidays: Vec::new(),
        }
    }

    /// Replace the weekend mask on this calendar.
    pub fn with_weekends(mut self, weekends: WeekendMask) -> Self {
        self.weekends = weekends;
        self
    }

    /// Configured weekend mask.
    pub const fn weekends(&self) -> WeekendMask {
        self.weekends
    }

    /// Add a holiday date to the calendar.
    pub fn add(&mut self, description: &str, value: Date) -> &mut Self {
        self.holidays.push(HolidayDate {
            description: description.to_string(),
            value,
        });
        self
    }

    /// Configured holidays in insertion order.
    pub fn holidays(&self) -> &[HolidayDate] {
        &self.holidays
    }

    /// Whether `date` is an open business day.
    pub fn is_business_day(&self, date: Date) -> bool {
        !self.weekends.contains(date.weekday()) && !self.holidays.iter().any(|h| h.value == date)
    }

    /// `date` if open, else the latest preceding business day.
    pub fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        let mut cur = date;
        while !self.is_business_day(cur) {
            cur = cur
                .yesterday()
                .map_err(|_| CalendarError::NoPreviousBusinessDay(date))?;
        }
        Ok(cur)
    }

    /// `date` if open, else the earliest following business day.
    pub fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        let mut cur = date;
        while !self.is_business_day(cur) {
            cur = cur
                .tomorrow()
                .map_err(|_| CalendarError::NoNextBusinessDay(date))?;
        }
        Ok(cur)
    }

    /// Move `date` according to `calculation`.
    pub fn try_get_calculated_business_day(
        &self,
        date: Date,
        calculation: BusinessDayCalculation,
    ) -> Result<Date, CalendarError> {
        if calculation == BusinessDayCalculation::AnyDay {
            return Ok(date);
        }
        let open = self.is_business_day(date);
        calculate_from_neighbors(
            date,
            calculation,
            open,
            || {
                date.yesterday()
                    .ok()
                    .and_then(|d| self.try_get_previous_business_day(d).ok())
            },
            || {
                date.tomorrow()
                    .ok()
                    .and_then(|d| self.try_get_next_business_day(d).ok())
            },
        )
    }

    /// Compile this calendar into an immutable shared [`CalendarIndex`].
    pub fn to_index(&self) -> CalendarIndex {
        CalendarIndex::from_calendar(self)
    }

    /// Deterministic availability fingerprint ignoring metadata, descriptions, and insertion order.
    pub fn fingerprint(&self) -> u64 {
        crate::index::calendar_fingerprint(self)
    }

    /// Materialise a joint calendar whose open days are open in every constituent calendar.
    ///
    /// Constituent `is_default` flags are ignored; the returned calendar uses `name` and
    /// `is_default`.
    pub fn combine(
        name: &str,
        is_default: bool,
        calendars: &[&Calendar],
    ) -> Result<Self, CalendarError> {
        if calendars.is_empty() {
            return Err(CalendarError::EmptyAggregate);
        }

        let mut weekends = calendars[0].weekends;
        for cal in &calendars[1..] {
            weekends = weekends.union(cal.weekends)?;
        }

        let mut combined = Calendar::new(name, is_default).with_weekends(weekends);
        for cal in calendars {
            for h in &cal.holidays {
                combined.add(&h.description, h.value);
            }
        }
        Ok(combined)
    }
}

impl BusinessDayCalculator for Calendar {
    fn is_business_day(&self, date: Date) -> bool {
        Calendar::is_business_day(self, date)
    }

    fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        Calendar::try_get_previous_business_day(self, date)
    }

    fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        Calendar::try_get_next_business_day(self, date)
    }

    fn try_get_calculated_business_day(
        &self,
        date: Date,
        calculation: BusinessDayCalculation,
    ) -> Result<Date, CalendarError> {
        Calendar::try_get_calculated_business_day(self, date, calculation)
    }

    fn fingerprint(&self) -> Option<u64> {
        Some(Calendar::fingerprint(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn checked_trait_and_calendar_methods_at_boundaries() {
        let mut cal = Calendar::new("edge", false).with_weekends(WeekendMask::NONE);
        cal.add("min", Date::MIN).add("max", Date::MAX);
        for day in 1..=28 {
            cal.add("feb", date(2026, 2, day));
        }

        let calc: &dyn BusinessDayCalculator = &cal;
        assert!(calc.is_business_day(date(2026, 1, 2)));
        assert_eq!(
            calc.try_get_previous_business_day(Date::MIN),
            Err(CalendarError::NoPreviousBusinessDay(Date::MIN))
        );
        assert_eq!(
            calc.try_get_next_business_day(Date::MAX),
            Err(CalendarError::NoNextBusinessDay(Date::MAX))
        );
        assert_eq!(
            calc.try_get_calculated_business_day(
                date(2026, 2, 10),
                BusinessDayCalculation::NextBusinessDay
            ),
            Ok(date(2026, 3, 1))
        );
        assert_eq!(calc.fingerprint(), Some(cal.fingerprint()));
        assert_eq!(cal.fingerprint(), cal.to_index().fingerprint());
        assert_ne!(
            cal.fingerprint(),
            Calendar::new("empty", false).fingerprint()
        );

        assert_eq!(
            cal.try_get_calculated_business_day(
                Date::MIN,
                BusinessDayCalculation::PreviousBusinessDay
            ),
            Err(CalendarError::NoPreviousBusinessDay(Date::MIN))
        );
        assert_eq!(
            cal.try_get_calculated_business_day(Date::MAX, BusinessDayCalculation::NextBusinessDay),
            Err(CalendarError::NoNextBusinessDay(Date::MAX))
        );
        assert_eq!(
            cal.try_get_calculated_business_day(
                date(2026, 2, 10),
                BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious
            ),
            Err(CalendarError::NoBusinessDayInMonth {
                year: 2026,
                month: 2
            })
        );
    }
}
