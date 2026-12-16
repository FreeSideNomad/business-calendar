//! Recurring schedules: dates that repeat daily, monthly or at month end, moved to business days
//! by a [`BusinessDayCalculation`].

use std::collections::HashSet;

use jiff::Span;
use jiff::civil::Date;

use crate::calculation::{add_days, checked_days_between};
use crate::{BusinessDayCalculation, CalendarError, CalendarIndex};

/// How far ahead a schedule runs when it has no end: [`horizon`] of its start date.
pub const HORIZON_YEARS: u32 = 50;

/// `start` plus [`HORIZON_YEARS`], if representable: the last date a schedule without an end
/// is due.
#[must_use]
pub fn horizon(start: Date) -> Option<Date> {
    add_months(start, 12 * i64::from(HORIZON_YEARS))
}

/// The unit of a schedule's interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum Frequency {
    /// Every `interval` days.
    Daily,
    /// Every `interval` months on the start date's day, clamped to the month end.
    Monthly,
    /// The last day of every `interval` months, from the start date's month.
    MonthEnd,
}

/// How a schedule ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum EndType {
    /// Runs to the [`horizon`].
    NoEnd,
    /// Runs to an end date (inclusive).
    EndDate,
    /// Runs for a number of repeats.
    EndRepeats,
}

/// A recurring schedule.
///
/// Its scheduled dates are the recurrence from `start_date` by `frequency` and `interval`, until
/// `end_type` ends it. Each is moved to a business day by `adjustment`, which needs a calendar
/// unless it is [`BusinessDayCalculation::AnyDay`]. The due dates are those dates, plus
/// `include_dates`, minus `exclude_dates`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Schedule {
    /// The first scheduled date (for [`Frequency::MonthEnd`], a date in the first month).
    pub start_date: Date,
    /// How it ends.
    pub end_type: EndType,
    /// The unit of the interval.
    pub frequency: Frequency,
    /// The interval in days or months. Below 1, the schedule has only its first date.
    pub interval: i64,
    /// How a scheduled date on a non-business day moves.
    #[cfg_attr(feature = "serde", serde(default))]
    pub adjustment: BusinessDayCalculation,
    /// The last scheduled date (inclusive), for [`EndType::EndDate`].
    pub end_date: Option<Date>,
    /// The number of scheduled dates, for [`EndType::EndRepeats`].
    #[cfg_attr(feature = "serde", serde(default))]
    pub number_of_repeats: i64,
    /// Dates that are always due, as they are (unless also excluded).
    #[cfg_attr(feature = "serde", serde(default))]
    pub include_dates: Vec<Date>,
    /// Dates that are never due. Takes precedence over the recurrence and `include_dates`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub exclude_dates: Vec<Date>,
}

/// One due date of a schedule, with the scheduled date it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Occurrence {
    /// The scheduled date before business-day adjustment. For an included date, the date itself.
    pub scheduled: Date,
    /// The due date: `scheduled` moved by the schedule's adjustment.
    pub date: Date,
}

impl Schedule {
    /// A schedule with no adjustment, end date, repeats, included or excluded dates yet.
    #[must_use]
    pub const fn new(
        start_date: Date,
        end_type: EndType,
        frequency: Frequency,
        interval: i64,
    ) -> Self {
        Self {
            start_date,
            end_type,
            frequency,
            interval,
            adjustment: BusinessDayCalculation::AnyDay,
            end_date: None,
            number_of_repeats: 0,
            include_dates: Vec::new(),
            exclude_dates: Vec::new(),
        }
    }

    /// Set how scheduled dates on non-business days move.
    #[must_use]
    pub const fn with_adjustment(mut self, adjustment: BusinessDayCalculation) -> Self {
        self.adjustment = adjustment;
        self
    }

    /// Whether `date` is due, using `calendar` when the schedule adjusts dates.
    ///
    /// Scheduled dates after the [`horizon`] are not due, except for a schedule that is every day
    /// with no adjustment, end after repeats, or included or excluded dates.
    ///
    /// # Errors
    ///
    /// [`CalendarError::MissingCalendar`] if the schedule adjusts dates and `calendar` is `None`;
    /// the calendar's error if a scheduled date cannot be adjusted.
    pub fn is_due(
        &self,
        date: Date,
        calendar: Option<&CalendarIndex>,
    ) -> Result<bool, CalendarError> {
        let recurring = if self.adjustment == BusinessDayCalculation::AnyDay {
            self.scheduled_is_due(date, self.horizon_limit(date))
        } else {
            self.adjusted_is_due(date, self.calendar(calendar)?)?
        };
        if self.exclude_dates.contains(&date) {
            return Ok(false);
        }
        Ok(recurring || self.include_dates.contains(&date))
    }

    /// The due dates up to `to` (inclusive), using `calendar` when the schedule adjusts dates:
    /// the scheduled dates in order, each once, then the included dates in the order given,
    /// minus the excluded dates.
    ///
    /// # Errors
    ///
    /// As [`is_due`](Self::is_due).
    pub fn get_all_dates(
        &self,
        to: Date,
        calendar: Option<&CalendarIndex>,
    ) -> Result<Vec<Date>, CalendarError> {
        let cal = self.calendar(calendar)?;
        let upper = cal.map_or(to, |cal| self.scheduled_upper(cal, to));
        let scheduled = self.scheduled(Some((0, self.first_scheduled())), self.capped(upper));
        let mut dates: Vec<Date> = if cal.is_none() {
            // Unadjusted scheduled dates only increase, so each is new.
            scheduled.collect()
        } else {
            // Two scheduled dates can adjust to the same business day.
            let mut seen = HashSet::new();
            let mut dates = Vec::new();
            for scheduled in scheduled {
                let date = self.adjust(cal, scheduled)?;
                if date <= to && seen.insert(date) {
                    dates.push(date);
                }
            }
            dates
        };
        for &included in &self.include_dates {
            if included <= to && !dates.contains(&included) {
                dates.push(included);
            }
        }
        if !self.exclude_dates.is_empty() {
            dates.retain(|d| !self.exclude_dates.contains(d));
        }
        Ok(dates)
    }

    /// The due dates from `from` through `to`, each with the scheduled date it comes from: the
    /// scheduled dates whose adjusted date falls in the window, in schedule order, then the
    /// included dates in the window. Excluded dates are left out. The dates are exactly those
    /// [`is_due`](Self::is_due) accepts; two scheduled dates can adjust to the same due date, and
    /// an included date can also be a scheduled one.
    ///
    /// # Errors
    ///
    /// [`CalendarError::MissingCalendar`] if the schedule adjusts dates and `calendar` is `None`.
    /// The iterator yields the calendar's error if a scheduled date cannot be adjusted.
    pub fn occurrences<'a>(
        &'a self,
        from: Date,
        to: Date,
        calendar: Option<&'a CalendarIndex>,
    ) -> Result<impl Iterator<Item = Result<Occurrence, CalendarError>> + 'a, CalendarError> {
        let cal = self.calendar(calendar)?;
        let (lower, upper) = cal.map_or((from, to), |cal| {
            (
                self.scheduled_lower(cal, from),
                self.scheduled_upper(cal, to),
            )
        });
        let upper = self.capped(self.horizon_limit(upper).map_or(upper, |l| upper.min(l)));
        let excluded = move |d: &Date| self.exclude_dates.contains(d);
        let recurring = self
            .scheduled(self.first_scheduled_on_or_after(lower), upper)
            .map(move |scheduled| {
                self.adjust(cal, scheduled)
                    .map(|date| Occurrence { scheduled, date })
            })
            .filter(move |o| {
                o.as_ref().map_or(true, |o| {
                    from <= o.date && o.date <= to && !excluded(&o.date)
                })
            });
        let included = self
            .include_dates
            .iter()
            .filter(move |&&d| from <= d && d <= to && !excluded(&d))
            .map(|&d| {
                Ok(Occurrence {
                    scheduled: d,
                    date: d,
                })
            });
        Ok(recurring.chain(included))
    }

    // ---- the recurrence ---------------------------------------------------------------------

    /// `calendar`, required when the schedule adjusts dates; `None` when it does not.
    fn calendar<'a>(
        &self,
        calendar: Option<&'a CalendarIndex>,
    ) -> Result<Option<&'a CalendarIndex>, CalendarError> {
        if self.adjustment == BusinessDayCalculation::AnyDay {
            return Ok(None);
        }
        calendar
            .map(Some)
            .ok_or(CalendarError::MissingCalendar(self.adjustment))
    }

    /// Every day from the start, with nothing that needs the dates enumerated.
    fn is_simple_daily(&self) -> bool {
        self.frequency == Frequency::Daily
            && self.interval == 1
            && self.adjustment == BusinessDayCalculation::AnyDay
            && self.end_type != EndType::EndRepeats
            && self.include_dates.is_empty()
            && self.exclude_dates.is_empty()
    }

    /// The last scheduled date that can be due, if a scheduled date as late as `latest` could be
    /// past it: the [`horizon`], or none for a simple daily schedule. A date in a year less than
    /// [`HORIZON_YEARS`] after the start is before the horizon, so this skips the date arithmetic.
    fn horizon_limit(&self, latest: Date) -> Option<Date> {
        let years_on = i64::from(latest.year()) - i64::from(self.start_date.year());
        (years_on >= i64::from(HORIZON_YEARS) && !self.is_simple_daily())
            .then(|| horizon(self.start_date).unwrap_or(Date::MAX))
    }

    /// The inclusive end date, if the schedule uses [`EndType::EndDate`].
    const fn end(&self) -> Option<Date> {
        match self.end_type {
            EndType::EndDate => self.end_date,
            _ => None,
        }
    }

    /// `d`, or the end date if that is earlier.
    fn capped(&self, d: Date) -> Date {
        self.end().map_or(d, |e| e.min(d))
    }

    /// The first scheduled date: the start date, or the end of its month for
    /// [`Frequency::MonthEnd`].
    fn first_scheduled(&self) -> Date {
        match self.frequency {
            Frequency::MonthEnd => self.start_date.last_of_month(),
            _ => self.start_date,
        }
    }

    /// The scheduled date at zero-based `index`, ignoring the end, if representable.
    fn scheduled_at(&self, index: i64) -> Option<Date> {
        if index < 0 {
            return None;
        }
        if index == 0 {
            return Some(self.first_scheduled());
        }
        if self.interval < 1 {
            return None;
        }
        let delta = self.interval.checked_mul(index)?;
        match self.frequency {
            Frequency::Daily => add_days(self.start_date, delta),
            // Always offset from the start so month-end clamping never drifts.
            Frequency::Monthly => add_months(self.start_date, delta),
            Frequency::MonthEnd => {
                add_months(self.start_date.first_of_month(), delta).map(Date::last_of_month)
            }
        }
    }

    /// The zero-based index of `d` among the scheduled dates, ignoring the end.
    fn scheduled_index(&self, d: Date) -> Option<i64> {
        let first = self.first_scheduled();
        if d < first {
            return None;
        }
        if self.interval < 1 {
            return (d == first).then_some(0);
        }
        let steps = match self.frequency {
            Frequency::Daily => checked_days_between(self.start_date, d),
            Frequency::Monthly => {
                if d.day() != self.start_date.day().min(d.days_in_month()) {
                    return None;
                }
                months_between(self.start_date, d)
            }
            Frequency::MonthEnd => {
                if d.day() != d.days_in_month() {
                    return None;
                }
                months_between(first, d)
            }
        };
        (steps % self.interval == 0).then_some(steps / self.interval)
    }

    /// Whether `d` is a scheduled date within the end and on or before `limit`.
    fn scheduled_is_due(&self, d: Date, limit: Option<Date>) -> bool {
        let Some(index) = self.scheduled_index(d) else {
            return false;
        };
        self.end().is_none_or(|e| d <= e)
            && limit.is_none_or(|l| d <= l)
            && (self.end_type != EndType::EndRepeats || index < self.number_of_repeats)
    }

    /// The first scheduled date on or after `lower` (index and date), ignoring the end.
    fn first_scheduled_on_or_after(&self, lower: Date) -> Option<(i64, Date)> {
        let first = self.first_scheduled();
        if lower <= first {
            return Some((0, first));
        }
        if self.interval < 1 {
            return None;
        }
        let steps = match self.frequency {
            Frequency::Daily => checked_days_between(self.start_date, lower),
            Frequency::Monthly => months_between(self.start_date, lower),
            Frequency::MonthEnd => months_between(first, lower),
        };
        let mut index = steps.div_euclid(self.interval);
        loop {
            let d = self.scheduled_at(index)?;
            if d >= lower {
                return Some((index, d));
            }
            index = index.checked_add(1)?;
        }
    }

    /// Whether `date`, a business day, is the adjusted date of a scheduled date within the
    /// horizon. A scheduled date on a non-business day that cannot be adjusted is an error.
    fn adjusted_is_due(
        &self,
        date: Date,
        cal: Option<&CalendarIndex>,
    ) -> Result<bool, CalendarError> {
        let cal = cal.ok_or(CalendarError::MissingCalendar(self.adjustment))?;
        if !cal.is_business_day(date) {
            if self.scheduled_is_due(date, self.horizon_limit(date)) {
                cal.try_get_calculated_business_day(date, self.adjustment)?;
            }
            return Ok(false);
        }
        let Some(range) = cal.nominal_range(date, self.adjustment) else {
            return Ok(false);
        };
        let end = *range.end();
        let upper = self.capped(self.horizon_limit(end).map_or(end, |l| l.min(end)));
        Ok(self
            .scheduled(self.first_scheduled_on_or_after(*range.start()), upper)
            .next()
            .is_some())
    }

    /// The scheduled dates from `first` (index and date) while on or before `upper` and within
    /// the repeats.
    const fn scheduled(&self, first: Option<(i64, Date)>, upper: Date) -> Scheduled<'_> {
        Scheduled {
            schedule: self,
            next: first,
            upper,
        }
    }

    /// The earliest scheduled date whose adjusted date can fall on or after `from`.
    fn scheduled_lower(&self, cal: &CalendarIndex, from: Date) -> Date {
        match self.adjustment {
            BusinessDayCalculation::NextBusinessDay
            | BusinessDayCalculation::ClosestBusinessDayOrNext => cal
                .previous_before(from)
                .map_or(Date::MIN, |p| p.tomorrow().unwrap_or(Date::MIN)),
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious => from.first_of_month(),
            _ => from,
        }
    }

    /// The latest scheduled date whose adjusted date can fall on or before `to`.
    fn scheduled_upper(&self, cal: &CalendarIndex, to: Date) -> Date {
        let before_next_open = || {
            cal.next_after(to)
                .map_or(Date::MAX, |n| n.yesterday().unwrap_or(Date::MAX))
        };
        match self.adjustment {
            BusinessDayCalculation::PreviousBusinessDay
            | BusinessDayCalculation::ClosestBusinessDayOrNext => before_next_open(),
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious => {
                before_next_open().min(to.last_of_month())
            }
            _ => to,
        }
    }

    /// `scheduled` moved by the adjustment (unchanged with no calendar).
    fn adjust(&self, cal: Option<&CalendarIndex>, scheduled: Date) -> Result<Date, CalendarError> {
        cal.map_or(Ok(scheduled), |cal| {
            cal.try_get_calculated_business_day(scheduled, self.adjustment)
        })
    }
}

/// The scheduled dates of a schedule, in order, from a starting index and date while on or before
/// an upper date and within the repeats.
struct Scheduled<'a> {
    schedule: &'a Schedule,
    next: Option<(i64, Date)>,
    upper: Date,
}

impl Iterator for Scheduled<'_> {
    type Item = Date;

    fn next(&mut self) -> Option<Date> {
        let (index, d) = self.next.take()?;
        let s = self.schedule;
        if d > self.upper || (s.end_type == EndType::EndRepeats && index >= s.number_of_repeats) {
            return None;
        }
        self.next = index
            .checked_add(1)
            .and_then(|i| s.scheduled_at(i).map(|d| (i, d)));
        Some(d)
    }
}

/// `d` plus `n` months (clamped to the month end), if representable.
fn add_months(d: Date, n: i64) -> Option<Date> {
    d.checked_add(Span::new().try_months(n).ok()?).ok()
}

/// Whole calendar months from `a`'s month to `b`'s month.
fn months_between(a: Date, b: Date) -> i64 {
    (i64::from(b.year()) - i64::from(a.year())) * 12 + (i64::from(b.month()) - i64::from(a.month()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Calendar, WeekendMask};
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    /// A plain reference: walk the scheduled dates from index 0, adjust each, keep those up to
    /// `to`, then add included and remove excluded dates.
    fn reference_dates(
        s: &Schedule,
        to: Date,
        cal: Option<&CalendarIndex>,
    ) -> Result<Vec<Date>, CalendarError> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut k = 0i64;
        while let Some(u) = s.scheduled_at(k) {
            if s.end_type == EndType::EndRepeats && k >= s.number_of_repeats {
                break;
            }
            if s.end().is_some_and(|e| u > e) || checked_days_between(to, u) > 366 {
                break;
            }
            let adj = if s.adjustment == BusinessDayCalculation::AnyDay {
                u
            } else {
                cal.ok_or(CalendarError::MissingCalendar(s.adjustment))?
                    .try_get_calculated_business_day(u, s.adjustment)?
            };
            if adj <= to && seen.insert(adj) {
                out.push(adj);
            }
            if s.interval < 1 {
                break;
            }
            k += 1;
        }
        for &inc in &s.include_dates {
            if inc <= to && seen.insert(inc) {
                out.push(inc);
            }
        }
        out.retain(|dt| !s.exclude_dates.contains(dt));
        Ok(out)
    }

    proptest! {
        #[test]
        fn schedule_queries_agree_with_the_reference(
            start_off in 0i64..60,
            freq_idx in 0usize..3,
            end_idx in 0usize..3,
            interval in -1i64..=15,
            adj_idx in 0usize..5,
            end_off in 0i64..180,
            repeats in -1i64..=20,
            weekend_bits in 0u8..127,
            holiday_offs in prop::collection::vec(0i64..220, 0..25),
            inc_offs in prop::collection::vec(0i64..220, 0..6),
            exc_offs in prop::collection::vec(0i64..220, 0..6),
        ) {
            let base = d(2027, 1, 1);
            let start = add_days(base, start_off).unwrap();
            let freq = [Frequency::Daily, Frequency::Monthly, Frequency::MonthEnd][freq_idx];
            let end_type = [EndType::NoEnd, EndType::EndDate, EndType::EndRepeats][end_idx];
            let adj = [
                BusinessDayCalculation::AnyDay,
                BusinessDayCalculation::NextBusinessDay,
                BusinessDayCalculation::PreviousBusinessDay,
                BusinessDayCalculation::ClosestBusinessDayOrNext,
                BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
            ][adj_idx];

            let mut cal = Calendar::new("PROP", false)
                .with_weekends(WeekendMask::from_bits(weekend_bits).unwrap());
            for h in holiday_offs {
                cal.add("H", add_days(base, h).unwrap());
            }
            let cal_idx = cal.to_index();

            let mut s = Schedule::new(start, end_type, freq, interval).with_adjustment(adj);
            s.end_date = Some(add_days(base, end_off).unwrap());
            s.number_of_repeats = repeats;
            s.include_dates = inc_offs.iter().map(|&o| add_days(base, o).unwrap()).collect();
            s.exclude_dates = exc_offs.iter().map(|&o| add_days(base, o).unwrap()).collect();

            let to = add_days(base, 200).unwrap();
            let cal_opt = adj.requires_calendar().then_some(&cal_idx);

            match (reference_dates(&s, to, cal_opt), s.get_all_dates(to, cal_opt)) {
                (Ok(ref_dates), Ok(got_dates)) => {
                    prop_assert_eq!(&got_dates, &ref_dates);
                    let due: BTreeSet<Date> = got_dates.into_iter().collect();
                    let windowed: BTreeSet<Date> = s
                        .occurrences(base, to, cal_opt)
                        .unwrap()
                        .map(|o| o.unwrap().date)
                        .collect();
                    let due_in_window: BTreeSet<Date> = due.range(base..).copied().collect();
                    prop_assert_eq!(&windowed, &due_in_window, "occurrences in the window");
                    // A window inside the schedule: scheduled dates just outside it can adjust in.
                    let (mid_from, mid_to) = (add_days(base, 45).unwrap(), add_days(base, 150).unwrap());
                    let mid: BTreeSet<Date> = s
                        .occurrences(mid_from, mid_to, cal_opt)
                        .unwrap()
                        .map(|o| o.unwrap().date)
                        .collect();
                    let due_mid: BTreeSet<Date> = due.range(mid_from..=mid_to).copied().collect();
                    prop_assert_eq!(&mid, &due_mid, "occurrences in a window inside the schedule");
                    for off in 0..=200 {
                        let cur = add_days(base, off).unwrap();
                        prop_assert_eq!(s.is_due(cur, cal_opt).unwrap(), due.contains(&cur), "is_due on {}", cur);
                    }
                }
                (Err(_), Err(_)) => {}
                (r, g) => prop_assert!(false, "error mismatch: ref={r:?}, got={g:?}"),
            }
        }
    }

    #[test]
    fn the_horizon_ends_a_schedule_but_not_its_included_dates() {
        let mut s = Schedule::new(d(2020, 1, 1), EndType::NoEnd, Frequency::Daily, 2);
        let included = d(2072, 6, 15);
        s.include_dates.push(included);
        assert_eq!(horizon(d(2020, 1, 1)), Some(d(2070, 1, 1)));
        assert!(s.is_due(d(2069, 12, 31), None).unwrap());
        assert!(!s.is_due(d(2070, 1, 3), None).unwrap());
        assert!(s.is_due(included, None).unwrap());
        let late: Vec<_> = s
            .occurrences(d(2069, 12, 30), d(2075, 1, 1), None)
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            late,
            [
                Occurrence {
                    scheduled: d(2069, 12, 31),
                    date: d(2069, 12, 31)
                },
                Occurrence {
                    scheduled: included,
                    date: included
                },
            ]
        );
    }

    #[test]
    fn a_simple_daily_schedule_has_no_horizon() {
        let s = Schedule::new(d(2020, 1, 1), EndType::NoEnd, Frequency::Daily, 1);
        assert!(s.is_due(d(2090, 5, 5), None).unwrap());
        assert_eq!(
            s.occurrences(d(2090, 5, 5), d(2090, 5, 6), None)
                .unwrap()
                .count(),
            2
        );
    }

    #[test]
    fn occurrences_carry_the_scheduled_date_before_adjustment() {
        // 2026-01-31 is a Saturday: the next business day is Monday 2 February.
        let cal = Calendar::new("W", false).to_index();
        let s = Schedule::new(d(2026, 1, 31), EndType::NoEnd, Frequency::Monthly, 1)
            .with_adjustment(BusinessDayCalculation::NextBusinessDay);
        let got: Vec<_> = s
            .occurrences(d(2026, 2, 1), d(2026, 2, 28), Some(&cal))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            got,
            [Occurrence {
                scheduled: d(2026, 1, 31),
                date: d(2026, 2, 2)
            }]
        );
        assert!(s.is_due(d(2026, 2, 2), Some(&cal)).unwrap());
        assert!(!s.is_due(d(2026, 1, 31), Some(&cal)).unwrap());
    }

    #[test]
    fn an_adjusting_schedule_needs_a_calendar() {
        let s = Schedule::new(d(2026, 1, 15), EndType::NoEnd, Frequency::Monthly, 1)
            .with_adjustment(BusinessDayCalculation::NextBusinessDay);
        let missing = CalendarError::MissingCalendar(BusinessDayCalculation::NextBusinessDay);
        assert_eq!(s.is_due(d(2026, 1, 15), None), Err(missing.clone()));
        assert_eq!(s.get_all_dates(d(2026, 3, 1), None), Err(missing.clone()));
        assert!(matches!(
            s.occurrences(d(2026, 1, 1), d(2025, 12, 31), None),
            Err(e) if e == missing
        ));
    }

    #[test]
    fn an_unadjustable_date_is_an_error() {
        // Every day closed except Mondays, and the Mondays of January 2026 are holidays.
        let mut cal =
            Calendar::new("C", false).with_weekends(WeekendMask::from_bits(0b111_1110).unwrap());
        for day in [5, 12, 19, 26] {
            cal.add("H", d(2026, 1, day));
        }
        let cal = cal.to_index();
        let s = Schedule::new(d(2026, 1, 15), EndType::NoEnd, Frequency::Monthly, 1)
            .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious);
        let err = CalendarError::NoBusinessDayInMonth {
            year: 2026,
            month: 1,
        };
        assert_eq!(s.is_due(d(2026, 1, 15), Some(&cal)), Err(err.clone()));
        assert_eq!(
            s.get_all_dates(d(2026, 1, 31), Some(&cal)),
            Err(err.clone())
        );
        let first = s
            .occurrences(d(2026, 1, 1), d(2026, 1, 31), Some(&cal))
            .unwrap()
            .next();
        assert_eq!(first, Some(Err(err)));
    }

    #[test]
    fn scheduled_dates_and_indexes() {
        let s = Schedule::new(d(2026, 1, 31), EndType::NoEnd, Frequency::Monthly, 1);
        assert_eq!(s.scheduled_at(-1), None);
        assert_eq!(s.scheduled_at(0), Some(d(2026, 1, 31)));
        assert_eq!(s.scheduled_at(1), Some(d(2026, 2, 28)));
        assert_eq!(s.scheduled_at(2), Some(d(2026, 3, 31)));
        assert_eq!(s.scheduled_index(d(2026, 2, 28)), Some(1));
        assert_eq!(s.scheduled_index(d(2026, 2, 27)), None);
        let me = Schedule::new(d(2026, 2, 10), EndType::NoEnd, Frequency::MonthEnd, 2);
        assert_eq!(me.scheduled_at(0), Some(d(2026, 2, 28)));
        assert_eq!(me.scheduled_at(1), Some(d(2026, 4, 30)));
        assert_eq!(me.scheduled_index(d(2026, 3, 31)), None);
        assert_eq!(
            me.first_scheduled_on_or_after(d(2026, 3, 1)),
            Some((1, d(2026, 4, 30)))
        );
        let once = Schedule::new(d(2026, 2, 10), EndType::NoEnd, Frequency::Daily, 0);
        assert_eq!(once.scheduled_at(1), None);
        assert_eq!(once.first_scheduled_on_or_after(d(2026, 2, 11)), None);
        assert_eq!(
            once.get_all_dates(d(2027, 1, 1), None).unwrap(),
            [d(2026, 2, 10)]
        );
    }

    #[test]
    fn repeats_end_dates_and_exclusions() {
        let mut s = Schedule::new(d(2026, 1, 1), EndType::EndRepeats, Frequency::Monthly, 1);
        s.number_of_repeats = 3;
        s.exclude_dates.push(d(2026, 2, 1));
        assert_eq!(
            s.get_all_dates(d(2027, 1, 1), None).unwrap(),
            [d(2026, 1, 1), d(2026, 3, 1)]
        );
        assert!(!s.is_due(d(2026, 4, 1), None).unwrap());
        let mut e = Schedule::new(d(2026, 1, 1), EndType::EndDate, Frequency::Daily, 7);
        e.end_date = Some(d(2026, 1, 15));
        assert_eq!(
            e.get_all_dates(d(2027, 1, 1), None).unwrap(),
            [d(2026, 1, 1), d(2026, 1, 8), d(2026, 1, 15)]
        );
    }

    #[test]
    fn only_any_day_needs_no_calendar() {
        assert!(!BusinessDayCalculation::AnyDay.requires_calendar());
        for adj in [
            BusinessDayCalculation::NextBusinessDay,
            BusinessDayCalculation::PreviousBusinessDay,
            BusinessDayCalculation::ClosestBusinessDayOrNext,
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
        ] {
            assert!(adj.requires_calendar());
        }
    }

    #[test]
    fn only_a_plain_every_day_schedule_runs_past_the_horizon() {
        let past = d(2075, 1, 2); // a Wednesday, past the 2070 horizon
        let open_weekdays = Calendar::new("W", false).to_index();
        let plain = Schedule::new(d(2020, 1, 1), EndType::NoEnd, Frequency::Daily, 1);
        assert!(plain.is_due(past, None).unwrap());

        let mut repeats = plain.clone();
        repeats.end_type = EndType::EndRepeats;
        repeats.number_of_repeats = i64::MAX;
        let adjusted = plain
            .clone()
            .with_adjustment(BusinessDayCalculation::NextBusinessDay);
        let mut included = plain.clone();
        included.include_dates.push(d(2020, 1, 1));
        let mut excluded = plain;
        excluded.exclude_dates.push(d(2020, 1, 1));
        let monthly = Schedule::new(d(2020, 1, 2), EndType::NoEnd, Frequency::Monthly, 1);
        for s in [&repeats, &adjusted, &included, &excluded, &monthly] {
            assert!(!s.is_due(past, Some(&open_weekdays)).unwrap(), "{s:?}");
        }
    }

    #[test]
    fn modified_following_reaches_across_the_window_edges() {
        // Saturday 2027-07-03 moves forward to Monday 5 July; Saturday 2027-07-31 moves back to
        // Friday 30 July (Modified Following stays in the month).
        let cal = Calendar::new("W", false).to_index();
        let s = Schedule::new(d(2027, 7, 3), EndType::NoEnd, Frequency::Daily, 28)
            .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious);
        let dates = |from, to| -> Vec<Occurrence> {
            s.occurrences(from, to, Some(&cal))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(
            dates(d(2027, 7, 5), d(2027, 7, 5)),
            [Occurrence {
                scheduled: d(2027, 7, 3),
                date: d(2027, 7, 5)
            }]
        );
        assert_eq!(
            dates(d(2027, 7, 30), d(2027, 7, 30)),
            [Occurrence {
                scheduled: d(2027, 7, 31),
                date: d(2027, 7, 30)
            }]
        );
    }

    #[test]
    fn monthly_schedules_cross_years() {
        let s = Schedule::new(d(2026, 11, 30), EndType::NoEnd, Frequency::Monthly, 1);
        assert!(s.is_due(d(2027, 2, 28), None).unwrap());
        assert!(s.is_due(d(2028, 11, 30), None).unwrap());
        assert_eq!(
            s.first_scheduled_on_or_after(d(2027, 3, 1)),
            Some((4, d(2027, 3, 30)))
        );
        let me = Schedule::new(d(2026, 11, 5), EndType::NoEnd, Frequency::MonthEnd, 3);
        assert!(me.is_due(d(2027, 2, 28), None).unwrap());
        assert!(!me.is_due(d(2027, 1, 31), None).unwrap());
    }
}
