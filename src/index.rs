//! Two-tier immutable availability index with O(1)/O(log H) lookups and inverse ranges.

use std::fmt;
use std::ops::RangeInclusive;
use std::sync::{Arc, OnceLock};

use jiff::civil::Date;

use crate::calculation::{
    BusinessDayCalculation, BusinessDayCalculator, MIN_WEEKDAY_IDX, TOTAL_DAYS, add_days,
    calculate_from_neighbors, checked_days_between, date_to_ordinal, ordinal_to_date,
};
use crate::calendar::Calendar;
use crate::error::CalendarError;
use crate::weekend::WeekendMask;

const NUM_WORDS: usize = TOTAL_DAYS.div_ceil(64);
const NUM_GROUPS: usize = NUM_WORDS.div_ceil(64);
const _: () = assert!(TOTAL_DAYS % 64 != 0);
const LAST_WORD_MASK: u64 = (1u64 << (TOTAL_DAYS % 64)) - 1;

/// Immutable compiled calendar availability index with fast neighbor lookups and inverse ranges.
///
/// Weekly calendars compile into a compact `(WeekendMask, sorted non-weekend holidays)` tier
/// in microseconds without materialising a full-domain bitmap. Arbitrary closures via
/// [`CalendarIndex::from_predicate`] compile into a 64-word-grouped availability bitmap across
/// `Date::MIN..=Date::MAX` (~7.3M dates, ~0.9 MiB) with bounded O(1) adjacent business-day
/// lookup regardless of closure run length.
#[derive(Clone)]
pub struct CalendarIndex {
    inner: Arc<IndexData>,
}

struct IndexData {
    kind: IndexKind,
    fingerprint: u64,
}

enum IndexKind {
    Weekly(WeeklyIndex),
    Bitmap(BitmapIndex),
}

struct WeeklyIndex {
    weekends: WeekendMask,
    /// Strictly sorted, deduplicated holidays that fall on non-weekend days.
    holidays: Vec<Date>,
}

struct BitmapIndex {
    words: Vec<u64>,
    summaries: Vec<u64>,
    prev_group: Vec<u32>,
    next_group: Vec<u32>,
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
    pub fn from_calendar(calendar: &Calendar) -> Result<Self, CalendarError> {
        let weekends = calendar.weekends();
        let mut holidays: Vec<Date> = calendar
            .holidays()
            .iter()
            .map(|h| h.value)
            .filter(|&d| !weekends.contains(d.weekday()))
            .collect();
        holidays.sort_unstable();
        holidays.dedup();
        Self::from_weekly_parts(weekends, holidays)
    }

    /// Build an index by sampling a predicate across all representable civil dates.
    ///
    /// Note that this evaluates `predicate` once for every date in `Date::MIN..=Date::MAX`
    /// (~7.3 million dates). Concrete [`Calendar`] values should use
    /// [`CalendarIndex::from_calendar`] or [`Calendar::to_index`] instead.
    pub fn from_predicate(predicate: impl Fn(Date) -> bool) -> Result<Self, CalendarError> {
        let mut words = vec![0u64; NUM_WORDS];
        let mut cur = Date::MIN;
        let mut ord = 0usize;
        loop {
            if predicate(cur) {
                words[ord / 64] |= 1u64 << (ord % 64);
            }
            ord += 1;
            match cur.tomorrow() {
                Ok(next) => cur = next,
                Err(_) => break,
            }
        }
        debug_assert_eq!(ord, TOTAL_DAYS);
        Self::from_bitmap_words(words)
    }

    /// Build a joint index representing the intersection of constituent indexes.
    pub fn intersection(indexes: &[Self]) -> Result<Self, CalendarError> {
        if indexes.is_empty() {
            return Err(CalendarError::EmptyAggregate);
        }
        if indexes.len() == 1 {
            return Ok(indexes[0].clone());
        }

        if indexes
            .iter()
            .all(|idx| matches!(idx.inner.kind, IndexKind::Weekly(_)))
        {
            return Self::intersect_weekly(indexes);
        }

        // At least one Bitmap index: start from the first Bitmap and intersect the rest in place.
        let mut bitmap_iter = indexes.iter().filter_map(|idx| match &idx.inner.kind {
            IndexKind::Bitmap(b) => Some(b),
            IndexKind::Weekly(_) => None,
        });
        let first_bitmap = bitmap_iter.next().expect("at least one bitmap index");
        let mut words = first_bitmap.words.clone();

        for other in bitmap_iter {
            for (dst, &src) in words.iter_mut().zip(&other.words) {
                *dst &= src;
            }
        }

        let mut combined_weekends = WeekendMask::NONE;
        for idx in indexes {
            if let IndexKind::Weekly(w) = &idx.inner.kind {
                combined_weekends = combined_weekends
                    .union(w.weekends)
                    .map_err(|_| CalendarError::NoBusinessDay)?;
                for &h in &w.holidays {
                    let ord = date_to_ordinal(h) as usize;
                    words[ord / 64] &= !(1u64 << (ord % 64));
                }
            }
        }
        if combined_weekends != WeekendMask::NONE {
            let patterns = weekly_patterns(combined_weekends);
            for (i, word) in words.iter_mut().enumerate() {
                *word &= patterns[i % 7];
            }
        }

        Self::from_bitmap_words(words)
    }

    fn intersect_weekly(indexes: &[Self]) -> Result<Self, CalendarError> {
        let mut weekends = WeekendMask::NONE;
        let mut total_holidays = 0usize;
        for idx in indexes {
            if let IndexKind::Weekly(w) = &idx.inner.kind {
                weekends = weekends
                    .union(w.weekends)
                    .map_err(|_| CalendarError::NoBusinessDay)?;
                total_holidays += w.holidays.len();
            }
        }

        let mut holidays = Vec::with_capacity(total_holidays);
        for idx in indexes {
            if let IndexKind::Weekly(w) = &idx.inner.kind {
                holidays.extend(
                    w.holidays
                        .iter()
                        .copied()
                        .filter(|&d| !weekends.contains(d.weekday())),
                );
            }
        }
        holidays.sort_unstable();
        holidays.dedup();
        Self::from_weekly_parts(weekends, holidays)
    }

    fn from_weekly_parts(
        weekends: WeekendMask,
        holidays: Vec<Date>,
    ) -> Result<Self, CalendarError> {
        let total_open_weekdays = open_rank(TOTAL_DAYS as u32, weekends);
        if holidays.len() as u64 == u64::from(total_open_weekdays) {
            return Err(CalendarError::NoBusinessDay);
        }
        let fingerprint = weekly_fingerprint(weekends, &holidays);
        Ok(Self {
            inner: Arc::new(IndexData {
                kind: IndexKind::Weekly(WeeklyIndex { weekends, holidays }),
                fingerprint,
            }),
        })
    }

    fn from_bitmap_words(words: Vec<u64>) -> Result<Self, CalendarError> {
        let (bitmap, fingerprint) = BitmapIndex::from_words(words)?;
        Ok(Self {
            inner: Arc::new(IndexData {
                kind: IndexKind::Bitmap(bitmap),
                fingerprint,
            }),
        })
    }

    /// Whether `date` is an open business day.
    pub fn is_business_day(&self, date: Date) -> bool {
        match &self.inner.kind {
            IndexKind::Weekly(w) => w.is_business_day(date),
            IndexKind::Bitmap(b) => b.is_business_day(date),
        }
    }

    /// Greatest business day strictly before `date`.
    pub fn previous_before(&self, date: Date) -> Option<Date> {
        match &self.inner.kind {
            IndexKind::Weekly(w) => w.previous_before(date),
            IndexKind::Bitmap(b) => b.previous_before(date),
        }
    }

    /// Smallest business day strictly after `date`.
    pub fn next_after(&self, date: Date) -> Option<Date> {
        match &self.inner.kind {
            IndexKind::Weekly(w) => w.next_after(date),
            IndexKind::Bitmap(b) => b.next_after(date),
        }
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
                        let gap = checked_days_between(p, value_date).ok()?;
                        add_days(value_date, -(gap / 2)).ok()?
                    }
                    None => Date::MIN,
                };
                let end = match self.next_after(value_date) {
                    Some(n) => {
                        let gap = checked_days_between(value_date, n).ok()?;
                        add_days(value_date, (gap - 1) / 2).ok()?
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

    fn to_index(&self) -> Result<CalendarIndex, CalendarError> {
        Ok(self.clone())
    }
}

impl WeeklyIndex {
    fn is_business_day(&self, date: Date) -> bool {
        !self.weekends.contains(date.weekday())
            && (self.holidays.is_empty() || self.holidays.binary_search(&date).is_err())
    }

    fn previous_before(&self, date: Date) -> Option<Date> {
        let ord = date_to_ordinal(date);
        if ord == 0 {
            return None;
        }
        let cur_ord = step_back_past_weekends(ord - 1, self.weekends)?;
        let cur_date = ordinal_to_date(cur_ord);
        if self.holidays.is_empty() {
            return Some(cur_date);
        }

        match self.holidays.binary_search(&cur_date) {
            Err(_) => Some(cur_date),
            Ok(hi) => {
                // Every holiday in a contiguous closed non-weekend run shares the same
                // `open_rank(holiday) - index`. Binary search for the run's start.
                let target = open_rank(cur_ord, self.weekends) - hi as u32;
                let mut left = 0usize;
                let mut right = hi;
                while left < right {
                    let mid = left + (right - left) / 2;
                    let mid_key =
                        open_rank(date_to_ordinal(self.holidays[mid]), self.weekends) - mid as u32;
                    if mid_key < target {
                        left = mid + 1;
                    } else {
                        right = mid;
                    }
                }
                let block_start_ord = date_to_ordinal(self.holidays[left]);
                if block_start_ord == 0 {
                    return None;
                }
                let cand_ord = step_back_past_weekends(block_start_ord - 1, self.weekends)?;
                Some(ordinal_to_date(cand_ord))
            }
        }
    }

    fn next_after(&self, date: Date) -> Option<Date> {
        let ord = date_to_ordinal(date);
        let next_ord = ord + 1;
        if next_ord as usize >= TOTAL_DAYS {
            return None;
        }
        let cur_ord = step_forward_past_weekends(next_ord, self.weekends)?;
        let cur_date = ordinal_to_date(cur_ord);
        if self.holidays.is_empty() {
            return Some(cur_date);
        }

        match self.holidays.binary_search(&cur_date) {
            Err(_) => Some(cur_date),
            Ok(lo) => {
                let target = open_rank(cur_ord, self.weekends) - lo as u32;
                let mut left = lo;
                let mut right = self.holidays.len() - 1;
                while left < right {
                    let mid = left + (right - left).div_ceil(2);
                    let mid_key =
                        open_rank(date_to_ordinal(self.holidays[mid]), self.weekends) - mid as u32;
                    if mid_key > target {
                        right = mid - 1;
                    } else {
                        left = mid;
                    }
                }
                let block_end_ord = date_to_ordinal(self.holidays[left]);
                let cand_ord = step_forward_past_weekends(block_end_ord + 1, self.weekends)?;
                Some(ordinal_to_date(cand_ord))
            }
        }
    }
}

impl BitmapIndex {
    fn from_words(mut words: Vec<u64>) -> Result<(Self, u64), CalendarError> {
        debug_assert_eq!(words.len(), NUM_WORDS);
        words[NUM_WORDS - 1] &= LAST_WORD_MASK;

        let mut summaries = vec![0u64; NUM_GROUPS];
        let mut any_open = false;
        let mut sum = 0u64;

        for (w, &word) in words.iter().enumerate() {
            sum = sum.wrapping_add(mix_word(w, word));
            if word != 0 {
                any_open = true;
                summaries[w / 64] |= 1u64 << (w % 64);
            }
        }

        if !any_open {
            return Err(CalendarError::NoBusinessDay);
        }

        let mut prev_group = vec![u32::MAX; NUM_GROUPS];
        let mut last_non_empty = u32::MAX;
        for (g, &s) in summaries.iter().enumerate() {
            prev_group[g] = last_non_empty;
            if s != 0 {
                last_non_empty = g as u32;
            }
        }

        let mut next_group = vec![u32::MAX; NUM_GROUPS];
        let mut next_non_empty = u32::MAX;
        for (g, &s) in summaries.iter().enumerate().rev() {
            next_group[g] = next_non_empty;
            if s != 0 {
                next_non_empty = g as u32;
            }
        }

        let fingerprint = finalize_fingerprint(sum);
        Ok((
            Self {
                words,
                summaries,
                prev_group,
                next_group,
            },
            fingerprint,
        ))
    }

    fn is_business_day(&self, date: Date) -> bool {
        let ord = date_to_ordinal(date) as usize;
        ((self.words[ord / 64] >> (ord % 64)) & 1) != 0
    }

    fn previous_before(&self, date: Date) -> Option<Date> {
        let ord = date_to_ordinal(date);
        if ord == 0 {
            return None;
        }
        let target = ord - 1;
        let word_idx = (target / 64) as usize;
        let bit_idx = target % 64;

        let mask = u64::MAX >> (63 - bit_idx);
        let w = self.words[word_idx] & mask;
        if w != 0 {
            let found_bit = 63 - w.leading_zeros();
            return Some(ordinal_to_date((word_idx as u32) * 64 + found_bit));
        }

        let group_idx = word_idx / 64;
        let word_in_group = (word_idx % 64) as u32;
        if word_in_group > 0 {
            let gmask = u64::MAX >> (64 - word_in_group);
            let s = self.summaries[group_idx] & gmask;
            if s != 0 {
                let found_word_in_group = 63 - s.leading_zeros();
                let found_word_idx = group_idx * 64 + found_word_in_group as usize;
                let found_bit = 63 - self.words[found_word_idx].leading_zeros();
                return Some(ordinal_to_date((found_word_idx as u32) * 64 + found_bit));
            }
        }

        let pg = self.prev_group[group_idx];
        if pg == u32::MAX {
            return None;
        }
        let pg = pg as usize;
        let s = self.summaries[pg];
        let found_word_in_group = 63 - s.leading_zeros();
        let found_word_idx = pg * 64 + found_word_in_group as usize;
        let found_bit = 63 - self.words[found_word_idx].leading_zeros();
        Some(ordinal_to_date((found_word_idx as u32) * 64 + found_bit))
    }

    fn next_after(&self, date: Date) -> Option<Date> {
        let ord = date_to_ordinal(date);
        let target = ord + 1;
        if target as usize >= TOTAL_DAYS {
            return None;
        }
        let word_idx = (target / 64) as usize;
        let bit_idx = target % 64;

        let mask = u64::MAX << bit_idx;
        let w = self.words[word_idx] & mask;
        if w != 0 {
            let found_bit = w.trailing_zeros();
            return Some(ordinal_to_date((word_idx as u32) * 64 + found_bit));
        }

        let group_idx = word_idx / 64;
        let word_in_group = (word_idx % 64) as u32;
        if word_in_group < 63 {
            let gmask = u64::MAX << (word_in_group + 1);
            let s = self.summaries[group_idx] & gmask;
            if s != 0 {
                let found_word_in_group = s.trailing_zeros();
                let found_word_idx = group_idx * 64 + found_word_in_group as usize;
                let found_bit = self.words[found_word_idx].trailing_zeros();
                return Some(ordinal_to_date((found_word_idx as u32) * 64 + found_bit));
            }
        }

        let ng = self.next_group[group_idx];
        if ng == u32::MAX {
            return None;
        }
        let ng = ng as usize;
        let s = self.summaries[ng];
        let found_word_in_group = s.trailing_zeros();
        let found_word_idx = ng * 64 + found_word_in_group as usize;
        let found_bit = self.words[found_word_idx].trailing_zeros();
        Some(ordinal_to_date((found_word_idx as u32) * 64 + found_bit))
    }
}

const _: () = assert!(MIN_WEEKDAY_IDX == 0);

#[inline]
const fn ordinal_weekday(ord: u32) -> u8 {
    (ord % 7) as u8
}

#[inline]
fn step_back_past_weekends(mut ord: u32, weekends: WeekendMask) -> Option<u32> {
    while weekends.contains_index(ordinal_weekday(ord)) {
        if ord == 0 {
            return None;
        }
        ord -= 1;
    }
    Some(ord)
}

#[inline]
fn step_forward_past_weekends(mut ord: u32, weekends: WeekendMask) -> Option<u32> {
    while (ord as usize) < TOTAL_DAYS && weekends.contains_index(ordinal_weekday(ord)) {
        ord += 1;
    }
    if (ord as usize) < TOTAL_DAYS {
        Some(ord)
    } else {
        None
    }
}

/// Bit `i` of the returned 7-bit mask is 1 iff weekday `i` (`0 = Monday .. 6 = Sunday`) is open.
#[inline]
const fn rotated_open_mask(weekends: WeekendMask) -> u8 {
    (!weekends.bits()) & 0x7f
}

/// Number of non-weekend dates strictly before `ord` in `0..=TOTAL_DAYS`.
#[inline]
const fn open_rank(ord: u32, weekends: WeekendMask) -> u32 {
    let rotated = rotated_open_mask(weekends);
    let weeks = ord / 7;
    let rem = ord % 7;
    let per_week = rotated.count_ones();
    let rem_mask = ((1u16 << rem) - 1) as u8;
    weeks * per_week + (rotated & rem_mask).count_ones()
}

/// Seven repeating 64-bit availability words (`word w` repeats with `w % 7` because `64 % 7 == 1`).
fn weekly_patterns(weekends: WeekendMask) -> [u64; 7] {
    let rotated = rotated_open_mask(weekends);
    let mut patterns = [0u64; 7];
    for (k, pattern) in patterns.iter_mut().enumerate() {
        let mut word = 0u64;
        for bit in 0..64 {
            if ((rotated >> ((k + bit) % 7)) & 1) != 0 {
                word |= 1u64 << bit;
            }
        }
        *pattern = word;
    }
    patterns
}

static WEEKLY_BASE_SUMS: [OnceLock<u64>; 127] = [const { OnceLock::new() }; 127];

fn base_weekly_sum(weekends: WeekendMask) -> u64 {
    let idx = usize::from(weekends.bits());
    *WEEKLY_BASE_SUMS[idx].get_or_init(|| {
        let patterns = weekly_patterns(weekends);
        let mut sum = 0u64;
        for w in 0..NUM_WORDS {
            let mut word = patterns[w % 7];
            if w == NUM_WORDS - 1 {
                word &= LAST_WORD_MASK;
            }
            sum = sum.wrapping_add(mix_word(w, word));
        }
        sum
    })
}

fn apply_holiday_word(sum: u64, patterns: &[u64; 7], word_idx: usize, holiday_mask: u64) -> u64 {
    let mut base_word = patterns[word_idx % 7];
    if word_idx == NUM_WORDS - 1 {
        base_word &= LAST_WORD_MASK;
    }
    let modified_word = base_word & !holiday_mask;
    sum.wrapping_sub(mix_word(word_idx, base_word))
        .wrapping_add(mix_word(word_idx, modified_word))
}

fn weekly_fingerprint(weekends: WeekendMask, holidays: &[Date]) -> u64 {
    let mut sum = base_weekly_sum(weekends);
    if !holidays.is_empty() {
        let patterns = weekly_patterns(weekends);
        let mut cur: Option<(usize, u64)> = None;
        for &holiday in holidays {
            let ord = date_to_ordinal(holiday) as usize;
            let word_idx = ord / 64;
            let bit = 1u64 << (ord % 64);
            match &mut cur {
                Some((w, mask)) if *w == word_idx => *mask |= bit,
                Some((w, mask)) => {
                    sum = apply_holiday_word(sum, &patterns, *w, *mask);
                    cur = Some((word_idx, bit));
                }
                None => cur = Some((word_idx, bit)),
            }
        }
        if let Some((w, mask)) = cur {
            sum = apply_holiday_word(sum, &patterns, w, mask);
        }
    }
    finalize_fingerprint(sum)
}

/// FNV-1a mix of `"business-calendar:index:v1"` with `(MIN_UNIX_DAY, MAX_UNIX_DAY, TOTAL_DAYS)`.
const FINGERPRINT_TAG: u64 = 0x3dd6_ed76_e8bc_6914;

#[inline]
const fn splitmix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[inline]
const fn mix_word(word_idx: usize, word: u64) -> u64 {
    splitmix64(word ^ (word_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

#[inline]
const fn finalize_fingerprint(sum: u64) -> u64 {
    let fp = splitmix64(FINGERPRINT_TAG ^ sum);
    if fp == 0 { 1 } else { fp }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::Calendar;
    use jiff::civil::date;

    #[test]
    fn debug_trait_impl_and_single_intersection() {
        let mut cal = Calendar::new("dbg", false);
        cal.add("NYD", date(2026, 1, 1));
        let idx = cal.to_index().unwrap();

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
        assert_eq!(calc.to_index().unwrap().fingerprint(), idx.fingerprint());
    }

    #[test]
    fn weekly_and_bitmap_fingerprints_match_and_mixed_intersection_works() {
        let mut cal = Calendar::new("match", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
        cal.add("H1", date(2026, 1, 1))
            .add("H2", date(2026, 1, 2)) // Friday weekend, normalized out
            .add("H3", date(2026, 1, 4));
        let weekly = cal.to_index().unwrap();
        let bitmap = CalendarIndex::from_predicate(|d| cal.is_business_day(d)).unwrap();
        assert_eq!(weekly.fingerprint(), bitmap.fingerprint());

        let only_jan = CalendarIndex::from_predicate(|d| d.month() != 1 || d.day() != 5).unwrap();
        let mixed = CalendarIndex::intersection(&[weekly, only_jan, bitmap]).unwrap();
        assert!(!mixed.is_business_day(date(2026, 1, 5)));
        assert!(!mixed.is_business_day(date(2026, 1, 4)));
        assert!(mixed.is_business_day(date(2026, 1, 6)));
    }

    #[test]
    fn weekly_contiguous_holiday_runs_and_bounds() {
        let mut cal = Calendar::new("runs", false).with_weekends(WeekendMask::NONE);
        // Contiguous run at Date::MIN and at Date::MAX, plus an interior multi-day run.
        cal.add("min0", Date::MIN)
            .add("min1", Date::MIN.tomorrow().unwrap())
            .add("max1", Date::MAX.yesterday().unwrap())
            .add("max0", Date::MAX)
            .add("mid1", date(2026, 5, 1))
            .add("mid2", date(2026, 5, 2))
            .add("mid3", date(2026, 5, 3));

        let idx = cal.to_index().unwrap();
        assert_eq!(idx.previous_before(Date::MIN.tomorrow().unwrap()), None);
        assert_eq!(
            idx.previous_before(date(2026, 5, 3)),
            Some(date(2026, 4, 30))
        );
        assert_eq!(idx.next_after(date(2026, 5, 1)), Some(date(2026, 5, 4)));
        assert_eq!(idx.next_after(Date::MAX.yesterday().unwrap()), None);

        // Extreme nominal ranges when no previous or no next open day exists.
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
    fn bitmap_multi_group_jumps_and_weekly_all_closed_error() {
        // Construct a sparse BitmapIndex directly across multiple 64-word groups to exercise
        // intra-word, intra-group summary, and inter-group prev_group/next_group paths.
        let mut words = vec![0u64; NUM_WORDS];
        let ord_a = 10u32; // group 0, word 0, bit 10
        let ord_b = 64u32 * 5 + 3; // group 0, word 5, bit 3
        let ord_c = 64u32 * (64 * 3 + 2) + 7; // group 3, word 2, bit 7
        for ord in [ord_a, ord_b, ord_c] {
            words[(ord / 64) as usize] |= 1u64 << (ord % 64);
        }
        let (bitmap, _fp) = BitmapIndex::from_words(words).unwrap();

        let da = ordinal_to_date(ord_a);
        let db = ordinal_to_date(ord_b);
        let dc = ordinal_to_date(ord_c);

        assert_eq!(bitmap.previous_before(da), None);
        assert_eq!(bitmap.previous_before(db), Some(da));
        assert_eq!(bitmap.previous_before(dc), Some(db));
        assert_eq!(bitmap.next_after(da), Some(db));
        assert_eq!(bitmap.next_after(db), Some(dc));
        assert_eq!(bitmap.next_after(dc), None);

        // Weekly all-closed rejection check via from_weekly_parts.
        let all_weekends = WeekendMask::from_bits(0x7e).unwrap(); // only Sunday open
        let total_sundays = open_rank(TOTAL_DAYS as u32, all_weekends) as usize;
        let all_sundays: Vec<Date> = (0..TOTAL_DAYS as u32)
            .filter(|&o| !all_weekends.contains_index(ordinal_weekday(o)))
            .map(ordinal_to_date)
            .collect();
        assert_eq!(all_sundays.len(), total_sundays);
        assert_eq!(
            CalendarIndex::from_weekly_parts(all_weekends, all_sundays).unwrap_err(),
            CalendarError::NoBusinessDay
        );
    }
}
