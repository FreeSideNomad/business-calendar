//! Immutable calendar availability index with fast intersections, neighbors, and inverse ranges.

use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

use jiff::civil::Date;

use crate::calculation::{
    BusinessDayCalculation, BusinessDayCalculator, add_days, calculate_from_neighbors,
    checked_days_between,
};
use crate::calendar::Calendar;
use crate::error::CalendarError;
use crate::weekend::WeekendMask;

/// Immutable compiled calendar availability wrapper with inverse ranges and intersections.
///
/// Weekly [`Calendar`] values normalize into `(WeekendMask, sorted non-weekend holidays)` for fast
/// set intersections and duplicate-free hashing. Custom [`BusinessDayCalculator`] implementations and
/// closures are wrapped directly by reference without scanning `Date::MIN..=Date::MAX`.
#[derive(Clone)]
pub struct CalendarIndex {
    inner: Arc<IndexData>,
}

struct IndexData {
    kind: IndexKind,
    fingerprint: u64,
}

enum IndexKind {
    Weekly {
        weekends: WeekendMask,
        holidays: Vec<Date>,
    },
    Dynamic {
        calculators: Vec<Arc<dyn BusinessDayCalculator>>,
    },
}

struct PredicateCalculator<F>(F);

impl<F: Fn(Date) -> bool + Send + Sync> BusinessDayCalculator for PredicateCalculator<F> {
    fn is_business_day(&self, date: Date) -> bool {
        (self.0)(date)
    }
}

impl fmt::Debug for CalendarIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CalendarIndex")
            .field("fingerprint", &self.inner.fingerprint)
            .finish_non_exhaustive()
    }
}

impl CalendarIndex {
    /// Build an index from a concrete [`Calendar`].
    pub fn from_calendar(calendar: &Calendar) -> Self {
        let (weekends, holidays) = normalized_weekly_parts(calendar);
        Self::from_weekly_parts(weekends, holidays)
    }

    /// Wrap a custom [`BusinessDayCalculator`] directly without scanning the date range.
    pub fn from_calculator(calculator: Arc<dyn BusinessDayCalculator>) -> Self {
        Self::new_dynamic(vec![calculator])
    }

    /// Wrap a closure predicate directly without scanning the date range.
    pub fn from_predicate<F>(predicate: F) -> Self
    where
        F: Fn(Date) -> bool + Send + Sync + 'static,
    {
        Self::from_calculator(Arc::new(PredicateCalculator(predicate)))
    }

    /// Build a joint index whose business days are open in every constituent index.
    pub fn intersection(indexes: &[Self]) -> Result<Self, CalendarError> {
        if indexes.is_empty() {
            return Err(CalendarError::EmptyAggregate);
        }
        if indexes.len() == 1 {
            return Ok(indexes[0].clone());
        }

        if indexes
            .iter()
            .all(|idx| matches!(idx.inner.kind, IndexKind::Weekly { .. }))
        {
            return Self::intersect_weekly(indexes);
        }

        let mut calculators: Vec<Arc<dyn BusinessDayCalculator>> =
            Vec::with_capacity(indexes.len());
        for idx in indexes {
            match &idx.inner.kind {
                IndexKind::Weekly { .. } => calculators.push(Arc::new(idx.clone())),
                IndexKind::Dynamic {
                    calculators: inner_calcs,
                } => calculators.extend(inner_calcs.iter().cloned()),
            }
        }
        Ok(Self::new_dynamic(calculators))
    }

    /// Intersect custom calculators. A day is open only if every calculator accepts it.
    ///
    /// Returns [`CalendarError::EmptyAggregate`] for an empty list. For prebuilt indexes
    /// use [`Self::intersection`] to merge weekly calendars ahead of time.
    pub fn from_calculators(
        calculators: Vec<Arc<dyn BusinessDayCalculator>>,
    ) -> Result<Self, CalendarError> {
        if calculators.is_empty() {
            return Err(CalendarError::EmptyAggregate);
        }
        Ok(Self::new_dynamic(calculators))
    }

    fn new_dynamic(calculators: Vec<Arc<dyn BusinessDayCalculator>>) -> Self {
        let fingerprint = dynamic_fingerprint(&calculators);
        Self {
            inner: Arc::new(IndexData {
                kind: IndexKind::Dynamic { calculators },
                fingerprint,
            }),
        }
    }

    fn intersect_weekly(indexes: &[Self]) -> Result<Self, CalendarError> {
        let mut weekends = WeekendMask::NONE;
        let mut total_holidays = 0usize;
        for idx in indexes {
            if let IndexKind::Weekly {
                weekends: w,
                holidays: h,
            } = &idx.inner.kind
            {
                weekends = weekends
                    .union(*w)
                    .map_err(|_| CalendarError::NoBusinessDay)?;
                total_holidays += h.len();
            }
        }

        let mut holidays = Vec::with_capacity(total_holidays);
        for idx in indexes {
            if let IndexKind::Weekly { holidays: h, .. } = &idx.inner.kind {
                holidays.extend(
                    h.iter()
                        .copied()
                        .filter(|&d| !weekends.contains(d.weekday())),
                );
            }
        }
        holidays.sort_unstable();
        holidays.dedup();
        Ok(Self::from_weekly_parts(weekends, holidays))
    }

    fn from_weekly_parts(weekends: WeekendMask, holidays: Vec<Date>) -> Self {
        let fingerprint = weekly_fingerprint(weekends, &holidays);
        Self {
            inner: Arc::new(IndexData {
                kind: IndexKind::Weekly { weekends, holidays },
                fingerprint,
            }),
        }
    }

    /// Whether `date` is an open business day.
    pub fn is_business_day(&self, date: Date) -> bool {
        match &self.inner.kind {
            IndexKind::Weekly { weekends, holidays } => {
                !weekends.contains(date.weekday())
                    && (holidays.is_empty() || holidays.binary_search(&date).is_err())
            }
            IndexKind::Dynamic { calculators } => {
                calculators.iter().all(|c| c.is_business_day(date))
            }
        }
    }

    /// Greatest business day strictly before `date`.
    pub fn previous_before(&self, date: Date) -> Option<Date> {
        let mut cur = date.yesterday().ok()?;
        while !self.is_business_day(cur) {
            cur = cur.yesterday().ok()?;
        }
        Some(cur)
    }

    /// Smallest business day strictly after `date`.
    pub fn next_after(&self, date: Date) -> Option<Date> {
        let mut cur = date.tomorrow().ok()?;
        while !self.is_business_day(cur) {
            cur = cur.tomorrow().ok()?;
        }
        Some(cur)
    }

    /// `date` if open, else the latest preceding business day.
    pub fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        if self.is_business_day(date) {
            Ok(date)
        } else {
            self.previous_before(date)
                .ok_or(CalendarError::NoPreviousBusinessDay(date))
        }
    }

    /// `date` if open, else the earliest following business day.
    pub fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        if self.is_business_day(date) {
            Ok(date)
        } else {
            self.next_after(date)
                .ok_or(CalendarError::NoNextBusinessDay(date))
        }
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
            || self.previous_before(date),
            || self.next_after(date),
        )
    }

    /// Inclusive nominal date range whose occurrences map to `value_date` under `calculation`.
    ///
    /// Returns `None` if no nominal date maps to `value_date` (which happens for every closed
    /// date under all business-day calculation conventions except [`BusinessDayCalculation::AnyDay`]).
    pub fn nominal_range(
        &self,
        value_date: Date,
        calculation: BusinessDayCalculation,
    ) -> Option<RangeInclusive<Date>> {
        if calculation == BusinessDayCalculation::AnyDay {
            return Some(value_date..=value_date);
        }
        if !self.is_business_day(value_date) {
            return None;
        }

        match calculation {
            BusinessDayCalculation::AnyDay => Some(value_date..=value_date),
            BusinessDayCalculation::PreviousBusinessDay => {
                let end = match self.next_after(value_date) {
                    Some(n) => n.yesterday().unwrap_or(Date::MAX),
                    None => Date::MAX,
                };
                Some(value_date..=end)
            }
            BusinessDayCalculation::NextBusinessDay => {
                let start = match self.previous_before(value_date) {
                    Some(p) => p.tomorrow().unwrap_or(Date::MIN),
                    None => Date::MIN,
                };
                Some(start..=value_date)
            }
            BusinessDayCalculation::ClosestBusinessDayOrNext => {
                let start = match self.previous_before(value_date) {
                    Some(p) => {
                        let gap = checked_days_between(p, value_date);
                        add_days(value_date, -(gap / 2))?
                    }
                    None => Date::MIN,
                };
                let end = match self.next_after(value_date) {
                    Some(n) => {
                        let gap = checked_days_between(value_date, n);
                        add_days(value_date, (gap - 1) / 2)?
                    }
                    None => Date::MAX,
                };
                Some(start..=end)
            }
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious => {
                let left_limit = match self.previous_before(value_date) {
                    Some(p) => p.tomorrow().unwrap_or(Date::MIN),
                    None => Date::MIN,
                };
                let start = left_limit.max(value_date.first_of_month());

                let end = match self.next_after(value_date) {
                    Some(n) if n.year() == value_date.year() && n.month() == value_date.month() => {
                        value_date
                    }
                    _ => value_date.last_of_month(),
                };
                Some(start..=end)
            }
        }
    }

    /// Deterministic order-independent availability fingerprint.
    pub fn fingerprint(&self) -> u64 {
        self.inner.fingerprint
    }
}

impl BusinessDayCalculator for CalendarIndex {
    fn is_business_day(&self, date: Date) -> bool {
        CalendarIndex::is_business_day(self, date)
    }

    fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        CalendarIndex::try_get_previous_business_day(self, date)
    }

    fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        CalendarIndex::try_get_next_business_day(self, date)
    }

    fn try_get_calculated_business_day(
        &self,
        date: Date,
        calculation: BusinessDayCalculation,
    ) -> Result<Date, CalendarError> {
        CalendarIndex::try_get_calculated_business_day(self, date, calculation)
    }

    fn fingerprint(&self) -> Option<u64> {
        Some(CalendarIndex::fingerprint(self))
    }
}

fn normalized_weekly_parts(calendar: &Calendar) -> (WeekendMask, Vec<Date>) {
    let weekends = calendar.weekends();
    let mut holidays: Vec<Date> = calendar
        .holidays()
        .iter()
        .map(|h| h.value)
        .filter(|&d| !weekends.contains(d.weekday()))
        .collect();
    holidays.sort_unstable();
    holidays.dedup();
    (weekends, holidays)
}

pub(crate) fn calendar_fingerprint(calendar: &Calendar) -> u64 {
    let (weekends, holidays) = normalized_weekly_parts(calendar);
    weekly_fingerprint(weekends, &holidays)
}

struct Fnv1a(u64);

impl Fnv1a {
    fn new(tag: &[u8]) -> Self {
        let mut h = Self(0xcbf2_9ce4_8422_2325);
        h.bytes(tag);
        h.byte(0xff);
        h
    }

    fn byte(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }

    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    fn finish(self) -> u64 {
        self.0.max(1)
    }
}

fn weekly_fingerprint(weekends: WeekendMask, holidays: &[Date]) -> u64 {
    let mut h = Fnv1a::new(b"business-calendar:weekly:v1");
    h.byte(weekends.bits());
    h.u64(holidays.len() as u64);
    for d in holidays {
        h.bytes(&d.year().to_le_bytes());
        h.byte(d.month() as u8);
        h.byte(d.day() as u8);
    }
    h.finish()
}

fn dynamic_fingerprint(calculators: &[Arc<dyn BusinessDayCalculator>]) -> u64 {
    let mut known: Vec<u64> = Vec::with_capacity(calculators.len());
    let mut opaque_count = 0u64;
    for calc in calculators {
        match calc.fingerprint() {
            Some(fp) => known.push(fp),
            None => opaque_count += 1,
        }
    }
    known.sort_unstable();

    let mut h = Fnv1a::new(b"business-calendar:dynamic:v1");
    h.u64(known.len() as u64);
    for fp in known {
        h.u64(fp);
    }
    h.u64(opaque_count);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::Calendar;
    use jiff::civil::date;

    #[test]
    fn empty_calculators_are_rejected() {
        assert_eq!(
            CalendarIndex::from_calculators(vec![]).unwrap_err(),
            CalendarError::EmptyAggregate
        );
    }

    #[test]
    fn debug_trait_impl_and_single_intersection() {
        let mut cal = Calendar::new("dbg", false);
        cal.add("NYD", date(2026, 1, 1));
        let idx = cal.to_index();

        let dbg = format!("{idx:?}");
        assert!(dbg.contains("CalendarIndex"));

        let single = CalendarIndex::intersection(std::slice::from_ref(&idx)).unwrap();
        assert_eq!(single.fingerprint(), idx.fingerprint());

        let calc: &dyn BusinessDayCalculator = &idx;
        assert!(calc.is_business_day(date(2026, 1, 2)));
        assert_eq!(
            calc.try_get_previous_business_day(date(2026, 1, 1)),
            Ok(date(2025, 12, 31))
        );
        assert_eq!(
            calc.try_get_next_business_day(date(2026, 1, 1)),
            Ok(date(2026, 1, 2))
        );
        assert_eq!(
            calc.try_get_calculated_business_day(
                date(2026, 1, 1),
                BusinessDayCalculation::NextBusinessDay
            ),
            Ok(date(2026, 1, 2))
        );
        assert_eq!(calc.fingerprint(), Some(idx.fingerprint()));
    }

    #[test]
    fn mixed_weekly_and_dynamic_intersection_and_fingerprints() {
        let mut cal = Calendar::new("match", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
        cal.add("H1", date(2026, 1, 1))
            .add("H2", date(2026, 1, 2)) // Friday weekend, normalized out
            .add("H3", date(2026, 1, 4));
        let weekly = cal.to_index();
        let pred = CalendarIndex::from_predicate(|d| d.month() != 1 || d.day() != 5);
        assert_ne!(pred.fingerprint(), 0);

        let mixed = CalendarIndex::intersection(&[weekly.clone(), pred.clone()]).unwrap();
        let mixed_rev = CalendarIndex::intersection(&[pred, weekly]).unwrap();
        assert_eq!(mixed.fingerprint(), mixed_rev.fingerprint());

        // Same month/day across different years must hash differently (exercises year bytes),
        // and Dynamic indexes with known calendars vs 1/2 opaque calculators must differ cleanly.
        let mut cal_2027 = Calendar::new("y27", false);
        cal_2027.add("H1", date(2027, 1, 5));
        let mut cal_2028 = Calendar::new("y28", false);
        cal_2028.add("H1", date(2028, 1, 5));
        assert_ne!(cal_2027.fingerprint(), cal_2028.fingerprint());

        let agg_k1 = CalendarIndex::from_calculators(vec![Arc::new(cal_2027)]).unwrap();
        let agg_k2 = CalendarIndex::from_calculators(vec![Arc::new(cal_2028)]).unwrap();
        assert_ne!(agg_k1.fingerprint(), agg_k2.fingerprint());

        struct Opaque(i8);
        impl BusinessDayCalculator for Opaque {
            fn is_business_day(&self, d: Date) -> bool {
                d.day() != self.0
            }
        }
        let o1: Arc<dyn BusinessDayCalculator> = Arc::new(Opaque(1));
        let o2: Arc<dyn BusinessDayCalculator> = Arc::new(Opaque(2));
        let d_one = CalendarIndex::from_calculators(vec![o1.clone()]).unwrap();
        let d_two = CalendarIndex::from_calculators(vec![o1, o2]).unwrap();
        assert_ne!(d_one.fingerprint(), d_two.fingerprint());

        // Chaining another Weekly index flattens any Dynamic index cleanly.
        let extra =
            CalendarIndex::from_calendar(Calendar::new("E", false).add("E", date(2026, 1, 7)));
        let chained = CalendarIndex::intersection(&[mixed, extra]).unwrap();
        assert!(!chained.is_business_day(date(2026, 1, 5)));
        assert!(!chained.is_business_day(date(2026, 1, 4)));
        assert!(!chained.is_business_day(date(2026, 1, 7)));
        assert!(chained.is_business_day(date(2026, 1, 6)));
    }

    #[test]
    fn contiguous_holiday_runs_and_extreme_nominal_ranges() {
        let mut cal = Calendar::new("runs", false).with_weekends(WeekendMask::NONE);
        cal.add("min0", Date::MIN)
            .add("min1", Date::MIN.tomorrow().unwrap())
            .add("max1", Date::MAX.yesterday().unwrap())
            .add("max0", Date::MAX)
            .add("mid1", date(2026, 5, 1))
            .add("mid2", date(2026, 5, 2))
            .add("mid3", date(2026, 5, 3));

        let idx = cal.to_index();
        assert_eq!(idx.previous_before(Date::MIN.tomorrow().unwrap()), None);
        assert_eq!(
            idx.previous_before(date(2026, 5, 3)),
            Some(date(2026, 4, 30))
        );
        assert_eq!(idx.next_after(date(2026, 5, 1)), Some(date(2026, 5, 4)));
        assert_eq!(idx.next_after(Date::MAX.yesterday().unwrap()), None);

        let min_open = Date::MIN.tomorrow().unwrap().tomorrow().unwrap();
        let max_open = Date::MAX.yesterday().unwrap().yesterday().unwrap();
        assert_eq!(
            idx.nominal_range(min_open, BusinessDayCalculation::NextBusinessDay),
            Some(Date::MIN..=min_open)
        );
        assert_eq!(
            idx.nominal_range(max_open, BusinessDayCalculation::PreviousBusinessDay),
            Some(max_open..=Date::MAX)
        );
        assert_eq!(
            idx.nominal_range(min_open, BusinessDayCalculation::ClosestBusinessDayOrNext),
            Some(Date::MIN..=min_open)
        );
        assert_eq!(
            idx.nominal_range(max_open, BusinessDayCalculation::ClosestBusinessDayOrNext),
            Some(max_open..=Date::MAX)
        );
        assert_eq!(
            idx.nominal_range(
                min_open,
                BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious
            ),
            Some(Date::MIN..=min_open)
        );
    }

    #[test]
    fn weekly_intersection_rejects_disjoint_weekends() {
        let a = Calendar::new("A", false)
            .with_weekends(WeekendMask::from_bits(0b000_1111).unwrap())
            .to_index();
        let b = Calendar::new("B", false)
            .with_weekends(WeekendMask::from_bits(0b111_0000).unwrap())
            .to_index();
        assert_eq!(
            CalendarIndex::intersection(&[a, b]).unwrap_err(),
            CalendarError::NoBusinessDay
        );
    }
}
