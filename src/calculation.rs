//! Business-day calculation conventions, calculator trait, and checked civil-date helpers.

use jiff::civil::Date;

use crate::error::CalendarError;

/// How a non-business date is moved to a business day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum BusinessDayCalculation {
    /// Keep the date as-is.
    #[default]
    AnyDay,
    /// The date itself if open, otherwise the closest preceding business day.
    PreviousBusinessDay,
    /// The date itself if open, otherwise the closest following business day.
    NextBusinessDay,
    /// Closest business day; ties choose the following business day.
    ClosestBusinessDayOrNext,
    /// Next business day if in the same year and month, else previous business day in that month.
    NextBusinessDayThisMonthOrPrevious,
}

/// Trait for calendar predicates supporting checked business-day adjustment.
///
/// Only [`BusinessDayCalculator::is_business_day`] is required from implementers. The remaining
/// methods have default implementations using checked civil-date stepping. Implementers should
/// represent pure/deterministic business-day rules and may optionally override
/// [`BusinessDayCalculator::fingerprint`] so [`CalendarIndex`](crate::CalendarIndex) can detect
/// definition changes across serialised reloads.
pub trait BusinessDayCalculator: Send + Sync {
    /// Whether `date` is an open business day.
    fn is_business_day(&self, date: Date) -> bool;

    /// `date` if open, else the latest preceding business day.
    fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        let mut cur = date;
        while !self.is_business_day(cur) {
            cur = cur
                .yesterday()
                .map_err(|_| CalendarError::NoPreviousBusinessDay(date))?;
        }
        Ok(cur)
    }

    /// `date` if open, else the earliest following business day.
    fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        let mut cur = date;
        while !self.is_business_day(cur) {
            cur = cur
                .tomorrow()
                .map_err(|_| CalendarError::NoNextBusinessDay(date))?;
        }
        Ok(cur)
    }

    /// Move `date` according to `calculation`.
    fn try_get_calculated_business_day(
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

    /// Optional deterministic availability fingerprint (`None` for opaque predicates).
    fn fingerprint(&self) -> Option<u64> {
        None
    }
}

/// Shared convention resolver given whether `date` is open and lazy strict neighbor lookups.
pub(crate) fn calculate_from_neighbors<FPrev, FNext>(
    date: Date,
    calculation: BusinessDayCalculation,
    is_open: bool,
    get_prev_strict: FPrev,
    get_next_strict: FNext,
) -> Result<Date, CalendarError>
where
    FPrev: FnOnce() -> Option<Date>,
    FNext: FnOnce() -> Option<Date>,
{
    if calculation == BusinessDayCalculation::AnyDay || is_open {
        return Ok(date);
    }

    match calculation {
        BusinessDayCalculation::AnyDay => Ok(date),
        BusinessDayCalculation::PreviousBusinessDay => {
            get_prev_strict().ok_or(CalendarError::NoPreviousBusinessDay(date))
        }
        BusinessDayCalculation::NextBusinessDay => {
            get_next_strict().ok_or(CalendarError::NoNextBusinessDay(date))
        }
        BusinessDayCalculation::ClosestBusinessDayOrNext => {
            match (get_prev_strict(), get_next_strict()) {
                (Some(prev), Some(next)) => {
                    let dp = checked_days_between(prev, date);
                    let dn = checked_days_between(date, next);
                    if dp < dn { Ok(prev) } else { Ok(next) }
                }
                (Some(prev), None) => Ok(prev),
                (None, Some(next)) => Ok(next),
                (None, None) => Err(CalendarError::NoBusinessDay),
            }
        }
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious => {
            if let Some(next) = get_next_strict()
                && next.year() == date.year()
                && next.month() == date.month()
            {
                return Ok(next);
            }
            if let Some(prev) = get_prev_strict()
                && prev.year() == date.year()
                && prev.month() == date.month()
            {
                return Ok(prev);
            }
            Err(CalendarError::NoBusinessDayInMonth {
                year: date.year(),
                month: date.month(),
            })
        }
    }
}

/// Closed-form proleptic Gregorian day count relative to `1970-01-01`.
#[inline]
pub(crate) const fn days_from_civil(year: i16, month: i8, day: i8) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let m = month as i64;
    let d = day as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Signed number of days `to - from`.
#[inline]
pub(crate) fn checked_days_between(from: Date, to: Date) -> i64 {
    days_from_civil(to.year(), to.month(), to.day())
        - days_from_civil(from.year(), from.month(), from.day())
}

/// Checked addition of `days` to `date`, returning [`CalendarError::DateOutOfRange`] on overflow.
#[inline]
pub(crate) fn add_days(date: Date, days: i64) -> Result<Date, CalendarError> {
    let span = jiff::Span::new()
        .try_days(days)
        .map_err(|_| CalendarError::DateOutOfRange)?;
    date.checked_add(span)
        .map_err(|_| CalendarError::DateOutOfRange)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    struct CustomBounds {
        open_from: Date,
        open_to: Date,
    }

    impl BusinessDayCalculator for CustomBounds {
        fn is_business_day(&self, d: Date) -> bool {
            d >= self.open_from && d <= self.open_to
        }
    }

    #[test]
    fn default_trait_methods_cover_all_conventions_and_errors() {
        let calc = CustomBounds {
            open_from: date(2026, 2, 10),
            open_to: date(2026, 2, 10),
        };
        let trait_obj: &dyn BusinessDayCalculator = &calc;
        assert_eq!(trait_obj.fingerprint(), None);

        assert_eq!(
            trait_obj
                .try_get_calculated_business_day(date(2026, 2, 15), BusinessDayCalculation::AnyDay),
            Ok(date(2026, 2, 15))
        );
        assert_eq!(
            trait_obj.try_get_calculated_business_day(
                date(2026, 2, 15),
                BusinessDayCalculation::PreviousBusinessDay
            ),
            Ok(date(2026, 2, 10))
        );
        assert_eq!(
            trait_obj.try_get_calculated_business_day(
                date(2026, 2, 5),
                BusinessDayCalculation::NextBusinessDay
            ),
            Ok(date(2026, 2, 10))
        );
        assert_eq!(
            trait_obj.try_get_calculated_business_day(
                date(2026, 2, 15),
                BusinessDayCalculation::ClosestBusinessDayOrNext
            ),
            Ok(date(2026, 2, 10))
        );
        assert_eq!(
            trait_obj.try_get_calculated_business_day(
                date(2026, 2, 15),
                BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious
            ),
            Ok(date(2026, 2, 10))
        );
        assert_eq!(
            trait_obj.try_get_calculated_business_day(
                date(2026, 3, 1),
                BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious
            ),
            Err(CalendarError::NoBusinessDayInMonth {
                year: 2026,
                month: 3
            })
        );

        struct NeverOpen;
        impl BusinessDayCalculator for NeverOpen {
            fn is_business_day(&self, _: Date) -> bool {
                false
            }
        }
        let closed: &dyn BusinessDayCalculator = &NeverOpen;
        assert_eq!(
            closed.try_get_calculated_business_day(
                date(2026, 1, 1),
                BusinessDayCalculation::ClosestBusinessDayOrNext
            ),
            Err(CalendarError::NoBusinessDay)
        );
    }

    #[test]
    fn checked_date_arithmetic_boundaries() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(days_from_civil(-1, 12, 31), -719_529);

        let span_days = checked_days_between(Date::MIN, Date::MAX);
        assert_eq!(add_days(Date::MIN, span_days), Ok(Date::MAX));
        assert_eq!(add_days(Date::MAX, -span_days), Ok(Date::MIN));
        assert_eq!(add_days(date(-9999, 1, 2), -1), Ok(Date::MIN));
        assert_eq!(add_days(Date::MIN, -1), Err(CalendarError::DateOutOfRange));
        assert_eq!(add_days(Date::MAX, 1), Err(CalendarError::DateOutOfRange));
        assert_eq!(
            add_days(Date::MAX, i64::MAX),
            Err(CalendarError::DateOutOfRange)
        );
        assert_eq!(add_days(date(2026, 1, 1), 31), Ok(date(2026, 2, 1)));
    }
}
