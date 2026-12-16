# Changelog

## 0.2.1 (2026-12-15)

Documentation only.
- The crate description mentions recurring schedules.
- README examples no longer show rustdoc's hidden lines on crates.io.

## 0.2.0 (2026-12-15)

Recurring schedules move here from `transaction-rules` (which uses them from 0.4.0).

- `Schedule`, `Frequency` and `EndType`: daily, monthly or month-end dates every `interval` days or
  months, ending never, on an end date or after a number of repeats, with included and excluded
  dates, moved to business days by a `BusinessDayCalculation`.
- `Schedule::is_due`, `Schedule::get_all_dates`, and `Schedule::occurrences`, which lists the due
  dates in a window with the scheduled date each comes from (`Occurrence`).
- `HORIZON_YEARS` and `horizon`: a schedule with no end runs 50 years from its start.
- `BusinessDayCalculation::requires_calendar`.
- `CalendarError::MissingCalendar`, for a schedule that adjusts dates queried without a calendar.
  `CalendarError` is `#[non_exhaustive]`, so nothing here breaks 0.1 code; the minor version marks
  the new schedule module.

## 0.1.1 (2026-12-13)

- Add the explicit crates.io documentation link to docs.rs.

## 0.1.0 (2026-12-13)

Initial standalone release extracted from `transaction-rules` and extended for checked calculations, configurable weekends, joint calendars, and compiled availability indexes:

- `BusinessDayCalculator` trait (`is_business_day` primitive + checked `try_get_*` defaults and optional `fingerprint`), `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, Rust edition 2024 / MSRV 1.85.
- `WeekendMask` (`NONE`, `SATURDAY_SUNDAY`, `FRIDAY_SATURDAY`, arbitrary non-empty weekday masks, `union`, and checked bitmask validation).
- `BusinessDayCalculation` (`AnyDay`, `PreviousBusinessDay`, `NextBusinessDay`, `ClosestBusinessDayOrNext`, `NextBusinessDayThisMonthOrPrevious` with year+month checks).
- `Calendar` and `HolidayDate` with checked `try_get_*` helpers, infallible `Calendar::to_index`, `Calendar::combine` (holiday union + weekend mask OR), and optional `serde` feature omitting default Sat/Sun weekend masks from JSON.
- Direct `CalendarIndex` (normalized `Weekly` sets + reference-backed `Dynamic` calculators/predicates) offering strict `previous_before` / `next_after`, exact inverse `nominal_range`, `intersection`, and order/description-independent `fingerprint()`.
- `CalendarIndex::from_calculators` for heterogeneous calculators and `CalendarIndex::intersection` for compiled indexes.
- `CalendarError` (`#[non_exhaustive]`) for all invalid configurations and impossible boundary lookups.
- Standalone integration, Serde, boundary, `proptest`, and 38-OECD-country test suites.
