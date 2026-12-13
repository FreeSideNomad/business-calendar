//! Heterogeneous joint calendars combining multiple [`BusinessDayCalculator`] instances.

use std::sync::Arc;

use jiff::civil::Date;

use crate::calculation::{BusinessDayCalculation, BusinessDayCalculator};
use crate::error::CalendarError;
use crate::index::CalendarIndex;

/// Heterogeneous joint calendar combining multiple [`BusinessDayCalculator`] instances.
#[derive(Debug, Clone)]
pub struct AggregateCalendar {
    index: CalendarIndex,
}

impl AggregateCalendar {
    /// Combine calculators by joint business-day intersection.
    pub fn new(calendars: Vec<Arc<dyn BusinessDayCalculator>>) -> Result<Self, CalendarError> {
        if calendars.is_empty() {
            return Err(CalendarError::EmptyAggregate);
        }
        let mut indexes = Vec::with_capacity(calendars.len());
        for cal in &calendars {
            indexes.push(cal.to_index()?);
        }
        Self::from_indexes(&indexes)
    }

    /// Combine pre-built indexes by joint business-day intersection.
    pub fn from_indexes(indexes: &[CalendarIndex]) -> Result<Self, CalendarError> {
        Ok(Self {
            index: CalendarIndex::intersection(indexes)?,
        })
    }

    /// Whether `date` is open in all constituent calendars.
    pub fn is_business_day(&self, date: Date) -> bool {
        self.index.is_business_day(date)
    }

    /// `date` if open, else the latest preceding joint business day.
    pub fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        self.index.try_get_previous_business_day(date)
    }

    /// `date` if open, else the earliest following joint business day.
    pub fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        self.index.try_get_next_business_day(date)
    }

    /// Move `date` according to `calculation`.
    pub fn try_get_calculated_business_day(
        &self,
        date: Date,
        calculation: BusinessDayCalculation,
    ) -> Result<Date, CalendarError> {
        self.index
            .try_get_calculated_business_day(date, calculation)
    }

    /// Underlying compiled joint [`CalendarIndex`].
    pub fn to_index(&self) -> Result<CalendarIndex, CalendarError> {
        Ok(self.index.clone())
    }

    /// Deterministic availability fingerprint.
    pub fn fingerprint(&self) -> u64 {
        self.index.fingerprint()
    }
}

impl BusinessDayCalculator for AggregateCalendar {
    fn is_business_day(&self, date: Date) -> bool {
        AggregateCalendar::is_business_day(self, date)
    }

    fn try_get_previous_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        AggregateCalendar::try_get_previous_business_day(self, date)
    }

    fn try_get_next_business_day(&self, date: Date) -> Result<Date, CalendarError> {
        AggregateCalendar::try_get_next_business_day(self, date)
    }

    fn try_get_calculated_business_day(
        &self,
        date: Date,
        calculation: BusinessDayCalculation,
    ) -> Result<Date, CalendarError> {
        AggregateCalendar::try_get_calculated_business_day(self, date, calculation)
    }

    fn to_index(&self) -> Result<CalendarIndex, CalendarError> {
        AggregateCalendar::to_index(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::Calendar;
    use jiff::civil::date;

    #[test]
    fn aggregate_trait_methods_delegate_consistently() {
        let mut cal = Calendar::new("US", false);
        cal.add("NYD", date(2026, 1, 1));
        let agg = AggregateCalendar::new(vec![Arc::new(cal)]).unwrap();
        let calc: &dyn BusinessDayCalculator = &agg;

        assert!(!calc.is_business_day(date(2026, 1, 1)));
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
        assert_eq!(calc.to_index().unwrap().fingerprint(), agg.fingerprint());
    }
}
