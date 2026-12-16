# business-calendar

[![crates.io](https://img.shields.io/crates/v/business-calendar.svg)](https://crates.io/crates/business-calendar)
[![docs.rs](https://docs.rs/business-calendar/badge.svg)](https://docs.rs/business-calendar)
[![CI](https://github.com/FreeSideNomad/business-calendar/actions/workflows/ci.yml/badge.svg)](https://github.com/FreeSideNomad/business-calendar/actions/workflows/ci.yml)

Business-day calendars, custom weekend masks, joint calendars (e.g. US + Canada or US + Israel), compiled immutable availability indexes (`CalendarIndex`), checked financial date adjustments, and recurring schedules for Rust (`#![forbid(unsafe_code)]`, Rust 1.85+).

## Features

- **Standard & configurable weekends:** `WeekendMask` defaults to Saturday/Sunday and supports custom non-working weekday bitmasks (e.g. `WeekendMask::FRIDAY_SATURDAY` for Israel) while preserving default-omitting Serde JSON compatibility.
- **Five financial adjustment conventions (`BusinessDayCalculation`):**
  - `AnyDay`
  - `PreviousBusinessDay`
  - `NextBusinessDay`
  - `ClosestBusinessDayOrNext` (equidistant ties resolve to the following business day)
  - `NextBusinessDayThisMonthOrPrevious` (Modified Following: same year & month, else previous business day in that month)
- **Joint calendars:**
  - `Calendar::combine` materialises multiple `Calendar` values into one serialisable joint calendar (holiday union + bitwise OR of weekend masks).
  - `CalendarIndex::from_calculators` intersects arbitrary `Arc<dyn BusinessDayCalculator>` implementations. Use `CalendarIndex::intersection` for compiled indexes. A joint day is open only when all calendars are open.
- **`CalendarIndex` (normalized weekly sets + direct calculator references):** Normalizes concrete `Calendar` definitions into deduplicated `(WeekendMask, sorted non-weekend holidays)` for order-independent `fingerprint()` hashes and merged intersections, wraps custom `BusinessDayCalculator` / predicate implementations directly by reference without scanning `Date::MIN..=Date::MAX`, and provides exact inverse nominal-date ranges (`nominal_range`).
- **Recurring schedules (`Schedule`):** daily, monthly or month-end dates every `interval` days or months, ending never (at a 50-year horizon), on an end date or after a number of repeats, with included and excluded dates, each moved to a business day by a `BusinessDayCalculation`. `is_due` and `get_all_dates` answer the usual questions; `occurrences` lists the due dates in a window with the scheduled date each comes from.
- **Checked arithmetic & optional Serde:** `Calendar::to_index` is infallible. Checked `try_get_*` methods and joint index builders return structured `CalendarError` variants (`InvalidWeekendMask`, `EmptyAggregate`, `NoBusinessDay`, `NoPreviousBusinessDay`, `NoNextBusinessDay`, `NoBusinessDayInMonth`, `MissingCalendar`). Optional `serde` feature (`jiff/serde` + `serde`).

## Usage

### Combining US + Canada settlement calendars

```rust
use business_calendar::{
    BusinessDayCalculation, Calendar, Date,
};

let mut us = Calendar::new("US", false);
us.add("New Year's Day", Date::new(2027, 1, 1).unwrap());
us.add("Independence Day (Observed)", Date::new(2027, 7, 5).unwrap());

let mut ca = Calendar::new("CA", false);
ca.add("New Year's Day", Date::new(2027, 1, 1).unwrap());
ca.add("Canada Day", Date::new(2027, 7, 1).unwrap());

let joint = Calendar::combine("US+CA", false, &[&us, &ca])?;

// Canada Day (Thu Jul 1) shifts to Fri Jul 2; US Observed Jul 5 (Mon) shifts Jul 3–5 to Tue Jul 6
assert_eq!(
    joint.try_get_calculated_business_day(
        Date::new(2027, 7, 1).unwrap(),
        BusinessDayCalculation::NextBusinessDay,
    )?,
    Date::new(2027, 7, 2).unwrap(),
);
assert_eq!(
    joint.try_get_calculated_business_day(
        Date::new(2027, 7, 4).unwrap(),
        BusinessDayCalculation::NextBusinessDay,
    )?,
    Date::new(2027, 7, 6).unwrap(),
);
# Ok::<(), business_calendar::CalendarError>(())
```

### Custom weekends & joint calculators (US + Israel)

```rust
use std::sync::Arc;
use business_calendar::{
    CalendarIndex, BusinessDayCalculation, Calendar, Date, WeekendMask,
};

let us = Calendar::new("US", false); // Sat + Sun weekend
let il = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY); // Fri + Sat weekend

let joint = CalendarIndex::from_calculators(vec![Arc::new(us), Arc::new(il)])?;
// Friday 2027-07-02 is closed in IL -> shifts through Sat/Sun to Monday Jul 5
assert_eq!(
    joint.try_get_calculated_business_day(
        Date::new(2027, 7, 2).unwrap(),
        BusinessDayCalculation::NextBusinessDay,
    )?,
    Date::new(2027, 7, 5).unwrap(),
);
// Modified Following on Saturday 2027-07-31 pulls back inside July to Thursday Jul 29
assert_eq!(
    joint.try_get_calculated_business_day(
        Date::new(2027, 7, 31).unwrap(),
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    )?,
    Date::new(2027, 7, 29).unwrap(),
);
# Ok::<(), business_calendar::CalendarError>(())
```

### Compiled `CalendarIndex` & inverse `nominal_range`

```rust
use business_calendar::{BusinessDayCalculation, Calendar, Date};

let cal = Calendar::new("WEEKEND", true);
let index = cal.to_index();

// Monday 2027-02-01 receives Saturday 2027-01-30, Sunday 2027-01-31, and Monday 2027-02-01 under NextBusinessDay:
assert_eq!(
    index.nominal_range(Date::new(2027, 2, 1).unwrap(), BusinessDayCalculation::NextBusinessDay),
    Some(Date::new(2027, 1, 30).unwrap()..=Date::new(2027, 2, 1).unwrap()),
);
```

### A monthly schedule on a calendar

```rust
use business_calendar::{BusinessDayCalculation, Calendar, Date, EndType, Frequency, Occurrence, Schedule};

let cal = Calendar::new("WEEKEND", false).to_index();
let mut payments = Schedule::new(Date::new(2027, 1, 31).unwrap(), EndType::EndRepeats, Frequency::Monthly, 1)
    .with_adjustment(BusinessDayCalculation::NextBusinessDay);
payments.number_of_repeats = 3;

// 31 January 2027 is a Sunday: the payment moves to Monday 1 February.
assert_eq!(
    payments.get_all_dates(Date::new(2027, 12, 31).unwrap(), Some(&cal))?,
    [
        Date::new(2027, 2, 1).unwrap(),
        Date::new(2027, 3, 1).unwrap(), // Sunday 28 February moves to Monday 1 March
        Date::new(2027, 3, 31).unwrap(),
    ],
);
assert!(payments.is_due(Date::new(2027, 3, 1).unwrap(), Some(&cal))?);
let first: Vec<Occurrence> = payments
    .occurrences(Date::new(2027, 2, 1).unwrap(), Date::new(2027, 2, 1).unwrap(), Some(&cal))?
    .collect::<Result<_, _>>()?;
assert_eq!(first[0].scheduled, Date::new(2027, 1, 31).unwrap());
# Ok::<(), business_calendar::CalendarError>(())
```

## Optional Serde Feature

```toml
[dependencies]
business-calendar = { version = "0.2", features = ["serde"] }
```

When `serde` is enabled, `BusinessDayCalculation`, `HolidayDate`, `WeekendMask`, `Calendar`, `Schedule`, `Frequency` and `EndType` derive `Serialize`/`Deserialize` (omitting `weekends` when equal to standard Saturday/Sunday), while compiled `CalendarIndex` values stay transient.

## Test Coverage

Includes unit tests, `proptest` mathematical invariants (bounds, idempotency, monotonicity, exact inverse `nominal_range`, commutativity/associativity), Serde wire-format tests, and 2026–2027 test calendars for all 38 OECD member countries in `tests/oecd_calendars.rs`.

## License

MIT
