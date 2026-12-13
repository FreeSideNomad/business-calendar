# business-calendar

[![crates.io](https://img.shields.io/crates/v/business-calendar.svg)](https://crates.io/crates/business-calendar)
[![docs.rs](https://docs.rs/business-calendar/badge.svg)](https://docs.rs/business-calendar)
[![CI](https://github.com/FreeSideNomad/business-calendar/actions/workflows/ci.yml/badge.svg)](https://github.com/FreeSideNomad/business-calendar/actions/workflows/ci.yml)

Business-day calendars, custom weekend masks, joint aggregate calendars (e.g. US + Canada or US + Israel), compiled immutable availability indexes (`CalendarIndex`), and checked financial date adjustments for Rust (`#![forbid(unsafe_code)]`, Rust 1.85+).

## Features

- **Standard & configurable weekends:** `WeekendMask` defaults to Saturday/Sunday and supports custom non-working weekday bitmasks (e.g. `WeekendMask::FRIDAY_SATURDAY` for Israel) while preserving default-omitting Serde JSON compatibility.
- **Five financial adjustment conventions (`BusinessDayCalculation`):**
  - `AnyDay`
  - `PreviousBusinessDay`
  - `NextBusinessDay`
  - `ClosestBusinessDayOrNext` (equidistant ties resolve to the following business day)
  - `NextBusinessDayThisMonthOrPrevious` (Modified Following: same year & month, else previous business day in that month)
- **Joint & aggregate calendars:**
  - `Calendar::combine` materialises multiple `Calendar` values into one serialisable joint calendar (holiday union + bitwise OR of weekend masks).
  - `AggregateCalendar` intersects arbitrary `Arc<dyn BusinessDayCalculator>` implementations and indexes (joint open day iff open in all constituent calendars).
- **`CalendarIndex` (normalized weekly sets + direct calculator references):** Normalizes concrete `Calendar` definitions into deduplicated `(WeekendMask, sorted non-weekend holidays)` for order-independent `fingerprint()` hashes and merged intersections, wraps custom `BusinessDayCalculator` / predicate implementations directly by reference without scanning `Date::MIN..=Date::MAX`, and provides exact inverse nominal-date ranges (`nominal_range`).
- **Checked arithmetic & optional Serde:** All `try_get_*` APIs and index builders return structured `CalendarError` variants (`InvalidWeekendMask`, `EmptyAggregate`, `NoBusinessDay`, `NoPreviousBusinessDay`, `NoNextBusinessDay`, `NoBusinessDayInMonth`, `DateOutOfRange`). Optional `serde` feature (`jiff/serde` + `serde`).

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

### Custom weekends & heterogeneous `AggregateCalendar` (US + Israel)

```rust
use std::sync::Arc;
use business_calendar::{
    AggregateCalendar, BusinessDayCalculation, Calendar, Date, WeekendMask,
};

let us = Calendar::new("US", false); // Sat + Sun weekend
let il = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY); // Fri + Sat weekend

let joint = AggregateCalendar::new(vec![Arc::new(us), Arc::new(il)])?;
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
let index = cal.to_index()?;

// Monday 2027-02-01 receives Saturday 2027-01-30, Sunday 2027-01-31, and Monday 2027-02-01 under NextBusinessDay:
assert_eq!(
    index.nominal_range(Date::new(2027, 2, 1).unwrap(), BusinessDayCalculation::NextBusinessDay),
    Some(Date::new(2027, 1, 30).unwrap()..=Date::new(2027, 2, 1).unwrap()),
);
# Ok::<(), business_calendar::CalendarError>(())
```

## Optional Serde Feature

```toml
[dependencies]
business-calendar = { version = "0.1", features = ["serde"] }
```

When `serde` is enabled, `BusinessDayCalculation`, `HolidayDate`, `WeekendMask`, and `Calendar` derive `Serialize`/`Deserialize` (omitting `weekends` when equal to standard Saturday/Sunday), while derived `HashSet` lookups and compiled `CalendarIndex` / `AggregateCalendar` stay transient.

## Test Coverage

Includes unit tests, `proptest` mathematical invariants (bounds, idempotency, monotonicity, exact inverse `nominal_range`, commutativity/associativity), Serde wire-format tests, and 2026–2027 test calendars for all 38 OECD member countries in `tests/oecd_calendars.rs`.

## License

MIT
