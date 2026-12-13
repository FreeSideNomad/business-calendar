use business_calendar::jiff::civil::date;
use business_calendar::{
    BusinessDayCalculation, BusinessDayCalculator, Calendar, CalendarError, CalendarIndex, Date,
    Weekday, WeekendMask,
};

fn d(year: i16, month: i8, day: i8) -> Date {
    date(year, month, day)
}

fn sample_calendar() -> Calendar {
    let mut c = Calendar::new("test", true);
    c.add("New Year", d(2025, 1, 1))
        .add("Founders", d(2025, 1, 31));
    c
}

#[test]
fn weekends_and_holidays_are_not_business_days() {
    let c = sample_calendar();
    assert!(c.is_business_day(d(2025, 1, 2)));
    assert!(!c.is_business_day(d(2025, 1, 1)), "holiday");
    assert!(!c.is_business_day(d(2025, 1, 4)), "Saturday");
    assert!(!c.is_business_day(d(2025, 1, 5)), "Sunday");
    assert_eq!(c.holidays().len(), 2);
    assert_eq!(c.holidays()[0].description, "New Year");
    assert_eq!(c.holidays()[1].value, d(2025, 1, 31));
}

#[test]
fn business_day_adjustments_legacy_and_checked() {
    use BusinessDayCalculation::*;

    let c = sample_calendar();
    let idx = c.to_index().expect("valid index");
    let sat = d(2025, 1, 4);
    let sun = d(2025, 1, 5);
    let open = d(2025, 1, 2);

    let cases = [
        (sat, AnyDay, sat),
        (sat, PreviousBusinessDay, d(2025, 1, 3)),
        (sat, NextBusinessDay, d(2025, 1, 6)),
        (sat, ClosestBusinessDayOrNext, d(2025, 1, 3)),
        (sun, ClosestBusinessDayOrNext, d(2025, 1, 6)),
        (open, PreviousBusinessDay, open),
        (open, NextBusinessDay, open),
        (open, ClosestBusinessDayOrNext, open),
        (open, NextBusinessDayThisMonthOrPrevious, open),
    ];

    for (input, mode, expected) in cases {
        assert_eq!(
            c.get_calculated_business_day(input, mode),
            expected,
            "legacy {input} under {mode:?}"
        );
        assert_eq!(
            c.try_get_calculated_business_day(input, mode),
            Ok(expected),
            "checked calendar {input} under {mode:?}"
        );
        assert_eq!(
            idx.try_get_calculated_business_day(input, mode),
            Ok(expected),
            "checked index {input} under {mode:?}"
        );
    }

    assert_eq!(c.get_previous_business_day(sat), d(2025, 1, 3));
    assert_eq!(c.get_next_business_day(sat), d(2025, 1, 6));
    assert_eq!(c.try_get_previous_business_day(sat), Ok(d(2025, 1, 3)));
    assert_eq!(c.try_get_next_business_day(sat), Ok(d(2025, 1, 6)));
    assert_eq!(idx.try_get_previous_business_day(sat), Ok(d(2025, 1, 3)));
    assert_eq!(idx.try_get_next_business_day(sat), Ok(d(2025, 1, 6)));
}

#[test]
fn closest_business_day_ties_go_to_the_next_one() {
    use BusinessDayCalculation::*;

    let mut c = Calendar::new("tie", false);
    c.add("Wednesday holiday", d(2025, 1, 8)); // Wed between open Tue 7 and Thu 9
    assert_eq!(
        c.get_calculated_business_day(d(2025, 1, 8), ClosestBusinessDayOrNext),
        d(2025, 1, 9)
    );
    assert_eq!(
        c.try_get_calculated_business_day(d(2025, 1, 8), ClosestBusinessDayOrNext),
        Ok(d(2025, 1, 9))
    );

    // Multi-day symmetric block: Tue..Thu closed between open Mon 13 and Fri 17.
    c.add("Tue", d(2025, 1, 14))
        .add("Wed", d(2025, 1, 15))
        .add("Thu", d(2025, 1, 16));
    let idx = c.to_index().unwrap();
    assert_eq!(
        idx.try_get_calculated_business_day(d(2025, 1, 14), ClosestBusinessDayOrNext),
        Ok(d(2025, 1, 13))
    );
    assert_eq!(
        idx.try_get_calculated_business_day(d(2025, 1, 15), ClosestBusinessDayOrNext),
        Ok(d(2025, 1, 17)),
        "exact 2-day tie must go forward to Friday"
    );
    assert_eq!(
        idx.try_get_calculated_business_day(d(2025, 1, 16), ClosestBusinessDayOrNext),
        Ok(d(2025, 1, 17))
    );
}

#[test]
fn next_business_day_this_month_or_previous_good_friday_and_month_end() {
    use BusinessDayCalculation::*;

    let c = sample_calendar();
    // Friday 31 January 2025 is a holiday and next business day is in February.
    assert_eq!(
        c.get_calculated_business_day(d(2025, 1, 31), NextBusinessDayThisMonthOrPrevious),
        d(2025, 1, 30)
    );
    assert_eq!(
        c.try_get_calculated_business_day(d(2025, 1, 31), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2025, 1, 30))
    );
    assert_eq!(
        c.get_calculated_business_day(d(2025, 1, 4), NextBusinessDayThisMonthOrPrevious),
        d(2025, 1, 6)
    );

    // Good Friday Mar 29, 2024: Sat Mar 30, Sun Mar 31, Mon Apr 1 -> rolls back to Thu Mar 28.
    let mut easter_cal = Calendar::new("easter", false);
    easter_cal.add("Good Friday", d(2024, 3, 29));
    let idx = easter_cal.to_index().unwrap();
    assert_eq!(
        easter_cal
            .try_get_calculated_business_day(d(2024, 3, 29), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2024, 3, 28))
    );
    assert_eq!(
        idx.try_get_calculated_business_day(d(2024, 3, 30), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2024, 3, 28))
    );
    assert_eq!(
        idx.try_get_calculated_business_day(d(2024, 3, 31), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2024, 3, 28))
    );
}

#[test]
fn modified_following_compares_year_and_month_across_year_boundary() {
    // Close all days from 2026-01-31 through 2027-01-03.
    // The next open business day after 2026-01-31 is 2027-01-04 (same month=1, different year!).
    let idx =
        CalendarIndex::from_predicate(|dt| dt < d(2026, 1, 31) || dt >= d(2027, 1, 4)).unwrap();

    assert_eq!(
        idx.try_get_calculated_business_day(
            d(2026, 1, 31),
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
        ),
        Ok(d(2026, 1, 30)),
        "must not jump to January of the following year"
    );
}

#[test]
fn weekend_mask_construction_bits_and_union() {
    assert_eq!(WeekendMask::default(), WeekendMask::SATURDAY_SUNDAY);
    assert_eq!(WeekendMask::NONE.bits(), 0);
    assert!(!WeekendMask::NONE.contains(Weekday::Saturday));
    assert!(!WeekendMask::NONE.contains(Weekday::Sunday));

    assert!(WeekendMask::SATURDAY_SUNDAY.contains(Weekday::Saturday));
    assert!(WeekendMask::SATURDAY_SUNDAY.contains(Weekday::Sunday));
    assert!(!WeekendMask::SATURDAY_SUNDAY.contains(Weekday::Friday));

    assert!(WeekendMask::FRIDAY_SATURDAY.contains(Weekday::Friday));
    assert!(WeekendMask::FRIDAY_SATURDAY.contains(Weekday::Saturday));
    assert!(!WeekendMask::FRIDAY_SATURDAY.contains(Weekday::Sunday));

    let empty = WeekendMask::new([]).expect("empty weekend mask is valid");
    assert_eq!(empty, WeekendMask::NONE);

    let custom = WeekendMask::new([Weekday::Wednesday, Weekday::Sunday, Weekday::Wednesday])
        .expect("custom subset");
    assert!(custom.contains(Weekday::Wednesday));
    assert!(custom.contains(Weekday::Sunday));
    assert!(!custom.contains(Weekday::Monday));
    assert!(!custom.contains(Weekday::Saturday));

    for bad in [0x7f_u8, 0x80, 0xff] {
        assert_eq!(
            WeekendMask::from_bits(bad),
            Err(CalendarError::InvalidWeekendMask(bad))
        );
    }

    let all_seven = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ];
    assert_eq!(
        WeekendMask::new(all_seven),
        Err(CalendarError::InvalidWeekendMask(0x7f))
    );

    let mon_to_thu = WeekendMask::new([
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
    ])
    .unwrap();
    let fri_to_sun =
        WeekendMask::new([Weekday::Friday, Weekday::Saturday, Weekday::Sunday]).unwrap();
    assert_eq!(
        mon_to_thu.union(fri_to_sun),
        Err(CalendarError::InvalidWeekendMask(0x7f))
    );

    let combined = WeekendMask::SATURDAY_SUNDAY
        .union(WeekendMask::FRIDAY_SATURDAY)
        .unwrap();
    assert!(combined.contains(Weekday::Friday));
    assert!(combined.contains(Weekday::Saturday));
    assert!(combined.contains(Weekday::Sunday));
    assert!(!combined.contains(Weekday::Thursday));

    let cal = Calendar::new("il", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
    assert_eq!(cal.weekends(), WeekendMask::FRIDAY_SATURDAY);
    assert!(!cal.is_business_day(d(2026, 1, 2))); // Friday
    assert!(!cal.is_business_day(d(2026, 1, 3))); // Saturday
    assert!(cal.is_business_day(d(2026, 1, 4))); // Sunday
}

#[test]
fn boundary_errors_and_legacy_clamping() {
    use BusinessDayCalculation::*;

    let mut min_closed = Calendar::new("min-closed", false).with_weekends(WeekendMask::NONE);
    min_closed.add("Min holiday", Date::MIN);
    let min_idx = min_closed.to_index().unwrap();

    assert_eq!(
        min_closed.try_get_previous_business_day(Date::MIN),
        Err(CalendarError::NoPreviousBusinessDay(Date::MIN))
    );
    assert_eq!(
        min_idx.try_get_previous_business_day(Date::MIN),
        Err(CalendarError::NoPreviousBusinessDay(Date::MIN))
    );
    assert_eq!(min_closed.get_previous_business_day(Date::MIN), Date::MIN);
    assert_eq!(
        min_closed.try_get_calculated_business_day(Date::MIN, AnyDay),
        Ok(Date::MIN)
    );
    // Only next exists at Date::MIN, so ClosestBusinessDayOrNext selects Date::MIN + 1 day.
    let min_next = Date::MIN.tomorrow().unwrap();
    assert_eq!(
        min_idx.try_get_calculated_business_day(Date::MIN, ClosestBusinessDayOrNext),
        Ok(min_next)
    );

    let mut max_closed = Calendar::new("max-closed", false).with_weekends(WeekendMask::NONE);
    max_closed.add("Max holiday", Date::MAX);
    let max_idx = max_closed.to_index().unwrap();

    assert_eq!(
        max_closed.try_get_next_business_day(Date::MAX),
        Err(CalendarError::NoNextBusinessDay(Date::MAX))
    );
    assert_eq!(
        max_idx.try_get_next_business_day(Date::MAX),
        Err(CalendarError::NoNextBusinessDay(Date::MAX))
    );
    assert_eq!(max_closed.get_next_business_day(Date::MAX), Date::MAX);
    assert_eq!(
        max_closed.try_get_calculated_business_day(Date::MAX, AnyDay),
        Ok(Date::MAX)
    );
    let max_prev = Date::MAX.yesterday().unwrap();
    assert_eq!(
        max_idx.try_get_calculated_business_day(Date::MAX, ClosestBusinessDayOrNext),
        Ok(max_prev)
    );

    // Completely closed February 2026 under Modified Following.
    let mut closed_feb = Calendar::new("closed-feb", false);
    for day in 1..=28 {
        closed_feb.add("closed", d(2026, 2, day));
    }
    let closed_feb_idx = closed_feb.to_index().unwrap();
    for probe in [d(2026, 2, 1), d(2026, 2, 15), d(2026, 2, 28)] {
        assert_eq!(
            closed_feb.try_get_calculated_business_day(probe, NextBusinessDayThisMonthOrPrevious),
            Err(CalendarError::NoBusinessDayInMonth {
                year: 2026,
                month: 2,
            })
        );
        assert_eq!(
            closed_feb_idx
                .try_get_calculated_business_day(probe, NextBusinessDayThisMonthOrPrevious),
            Err(CalendarError::NoBusinessDayInMonth {
                year: 2026,
                month: 2,
            })
        );
    }

    assert!(matches!(
        CalendarIndex::from_predicate(|_| false),
        Err(CalendarError::NoBusinessDay)
    ));
}

#[test]
fn index_strict_neighbors_and_nominal_ranges() {
    use BusinessDayCalculation::*;

    let mut c = Calendar::new("range-test", false);
    c.add("Wed holiday", d(2026, 1, 7))
        .add("New Year", d(2026, 1, 1));
    let idx = c.to_index().unwrap();

    // Strict previous_before / next_after vs inclusive try_get_*
    let open_tue = d(2026, 1, 6);
    assert_eq!(idx.try_get_previous_business_day(open_tue), Ok(open_tue));
    assert_eq!(idx.previous_before(open_tue), Some(d(2026, 1, 5)));
    assert_eq!(idx.try_get_next_business_day(open_tue), Ok(open_tue));
    assert_eq!(
        idx.next_after(open_tue),
        Some(d(2026, 1, 8)),
        "Wed Jan 7 is a holiday"
    );

    // Closed day: strict and inclusive match.
    let sat = d(2026, 1, 10);
    assert_eq!(idx.previous_before(sat), Some(d(2026, 1, 9)));
    assert_eq!(idx.next_after(sat), Some(d(2026, 1, 12)));

    // Extreme boundaries with open endpoints.
    let all_open = CalendarIndex::from_predicate(|_| true).unwrap();
    assert_eq!(all_open.previous_before(Date::MIN), None);
    assert_eq!(all_open.next_after(Date::MAX), None);
    assert_eq!(all_open.next_after(Date::MIN), Date::MIN.tomorrow().ok());
    assert_eq!(
        all_open.previous_before(Date::MAX),
        Date::MAX.yesterday().ok()
    );

    // AnyDay maps every date (even closed) to itself.
    assert_eq!(idx.nominal_range(sat, AnyDay), Some(sat..=sat));
    assert_eq!(
        idx.nominal_range(open_tue, AnyDay),
        Some(open_tue..=open_tue)
    );

    // Closed date has no nominal_range under business-day conventions.
    for mode in [
        PreviousBusinessDay,
        NextBusinessDay,
        ClosestBusinessDayOrNext,
        NextBusinessDayThisMonthOrPrevious,
    ] {
        assert_eq!(idx.nominal_range(sat, mode), None);
    }

    // Weekend Fri Jan 9 .. Mon Jan 12
    assert_eq!(
        idx.nominal_range(d(2026, 1, 9), PreviousBusinessDay),
        Some(d(2026, 1, 9)..=d(2026, 1, 11))
    );
    assert_eq!(
        idx.nominal_range(d(2026, 1, 12), NextBusinessDay),
        Some(d(2026, 1, 10)..=d(2026, 1, 12))
    );
    assert_eq!(
        idx.nominal_range(d(2026, 1, 9), ClosestBusinessDayOrNext),
        Some(d(2026, 1, 9)..=d(2026, 1, 10))
    );
    assert_eq!(
        idx.nominal_range(d(2026, 1, 12), ClosestBusinessDayOrNext),
        Some(d(2026, 1, 11)..=d(2026, 1, 12))
    );

    // Tie on Wed Jan 7 between open Tue Jan 6 and open Thu Jan 8 goes to Thu.
    assert_eq!(
        idx.nominal_range(d(2026, 1, 6), ClosestBusinessDayOrNext),
        Some(d(2026, 1, 6)..=d(2026, 1, 6))
    );
    assert_eq!(
        idx.nominal_range(d(2026, 1, 8), ClosestBusinessDayOrNext),
        Some(d(2026, 1, 7)..=d(2026, 1, 8))
    );

    // Modified Following across month start (Jan 1 holiday -> Jan 2) and month end (Jan 31 Sat -> Jan 30 Fri).
    assert_eq!(
        idx.nominal_range(d(2026, 1, 2), NextBusinessDayThisMonthOrPrevious),
        Some(d(2026, 1, 1)..=d(2026, 1, 2))
    );
    assert_eq!(
        idx.nominal_range(d(2026, 1, 30), NextBusinessDayThisMonthOrPrevious),
        Some(d(2026, 1, 30)..=d(2026, 1, 31))
    );
    assert_eq!(
        idx.nominal_range(d(2026, 2, 2), NextBusinessDayThisMonthOrPrevious),
        Some(d(2026, 2, 1)..=d(2026, 2, 2))
    );
}

#[test]
fn fingerprint_is_order_and_description_independent() {
    let mut a = Calendar::new("Alpha", true);
    a.add("First", d(2026, 1, 1)).add("Second", d(2026, 12, 25));

    let mut b = Calendar::new("Beta", false);
    b.add("Xmas", d(2026, 12, 25))
        .add("NYD", d(2026, 1, 1))
        .add("NYD duplicate", d(2026, 1, 1));

    let fa = a.to_index().unwrap().fingerprint();
    let fb = b.to_index().unwrap().fingerprint();
    assert_ne!(fa, 0);
    assert_eq!(fa, fb);

    let mut c = a.clone();
    c.add("Extra", d(2026, 7, 1));
    assert_ne!(fa, c.to_index().unwrap().fingerprint());

    let d_cal = a.clone().with_weekends(WeekendMask::FRIDAY_SATURDAY);
    assert_ne!(fa, d_cal.to_index().unwrap().fingerprint());
}

#[test]
fn calendar_equality_checks_metadata_weekends_and_holidays() {
    let a = sample_calendar();
    let b = sample_calendar();
    assert_eq!(a, b);
    assert_ne!(a, a.clone().with_weekends(WeekendMask::FRIDAY_SATURDAY));
}

#[test]
fn trait_default_methods_work_on_custom_calculator() {
    struct EverySecondDay;
    impl BusinessDayCalculator for EverySecondDay {
        fn is_business_day(&self, dt: Date) -> bool {
            dt.day() % 2 == 0
        }
    }

    let calc: &dyn BusinessDayCalculator = &EverySecondDay;
    assert_eq!(
        calc.try_get_previous_business_day(d(2026, 1, 3)),
        Ok(d(2026, 1, 2))
    );
    assert_eq!(
        calc.try_get_next_business_day(d(2026, 1, 3)),
        Ok(d(2026, 1, 4))
    );
    assert_eq!(
        calc.try_get_calculated_business_day(
            d(2026, 1, 3),
            BusinessDayCalculation::ClosestBusinessDayOrNext,
        ),
        Ok(d(2026, 1, 4))
    );
    let idx = calc.to_index().unwrap();
    assert!(!idx.is_business_day(d(2026, 1, 3)));
    assert!(idx.is_business_day(d(2026, 1, 4)));
}

#[test]
fn mutant_triage_cross_tier_bitmap_jumps_and_boundary_arithmetic() {
    use std::sync::Arc;

    // 1. Cross-tier WeeklyIndex vs BitmapIndex fingerprint parity (multi-holiday words,
    // asymmetric non-standard weekends, and Date::MAX last-word mask bits).
    for weekends in [
        WeekendMask::NONE,
        WeekendMask::FRIDAY_SATURDAY,
        WeekendMask::SATURDAY_SUNDAY,
    ] {
        let mut cal = Calendar::new("cross-tier", false).with_weekends(weekends);
        cal.add("W0-a", d(2027, 1, 4))
            .add("W0-b", d(2027, 1, 6))
            .add("W0-c", d(2027, 1, 11))
            .add("Min+1", d(-9999, 1, 4))
            .add("Max", Date::MAX);
        let weekly = cal.to_index().unwrap();
        let bitmap = CalendarIndex::from_predicate(|dt| cal.is_business_day(dt)).unwrap();
        assert_eq!(weekly.fingerprint(), bitmap.fingerprint());

        // Contiguous multi-holiday week exercises WeeklyIndex binary search and rotated_open_mask.
        let mut block = Calendar::new("block", false).with_weekends(weekends);
        for off in 0..10 {
            block.add("block", Date::new(2027, 3, 1 + off).unwrap());
        }
        let bw = block.to_index().unwrap();
        let bb = CalendarIndex::from_predicate(|dt| block.is_business_day(dt)).unwrap();
        assert_eq!(bw.fingerprint(), bb.fingerprint());
        for probe in 1..=14 {
            let p = d(2027, 3, probe);
            assert_eq!(
                bw.previous_before(p),
                bb.previous_before(p),
                "{weekends:?} {p}"
            );
            assert_eq!(bw.next_after(p), bb.next_after(p), "{weekends:?} {p}");
        }
    }

    // 2. Sparse BitmapIndex across multi-word (>64d) and multi-group (>4096d) boundaries.
    let sparse = CalendarIndex::from_predicate(|dt| {
        dt == d(2000, 1, 1) || dt == d(2000, 6, 1) || dt == d(2020, 1, 1)
    })
    .unwrap();
    assert_eq!(sparse.previous_before(d(2020, 1, 1)), Some(d(2000, 6, 1)));
    assert_eq!(sparse.previous_before(d(2027, 1, 1)), Some(d(2020, 1, 1)));
    assert_eq!(sparse.previous_before(d(2000, 6, 1)), Some(d(2000, 1, 1)));
    assert_eq!(sparse.previous_before(d(2000, 1, 1)), None);
    assert_eq!(sparse.next_after(d(2000, 1, 1)), Some(d(2000, 6, 1)));
    assert_eq!(sparse.next_after(d(2000, 6, 1)), Some(d(2020, 1, 1)));
    assert_eq!(sparse.next_after(d(1990, 1, 1)), Some(d(2000, 1, 1)));
    assert_eq!(sparse.next_after(d(2020, 1, 1)), None);

    // 3. Ancient/negative civil dates across Julian/Gregorian era transitions & Date::MIN.
    let bc_idx = Calendar::new("bc", false).to_index().unwrap();
    for probe in [d(-9999, 1, 2), d(-500, 3, 15), d(-1, 12, 31)] {
        let p = bc_idx.previous_before(probe).unwrap();
        let n = bc_idx.next_after(probe).unwrap();
        assert!(p < probe && probe < n);
        assert!(bc_idx.is_business_day(p) && bc_idx.is_business_day(n));
    }

    // 4. Trait-object `is_business_day` delegation on Calendar, CalendarIndex, and AggregateCalendar.
    fn check_dyn(c: &dyn BusinessDayCalculator, open: Date, closed: Date) {
        assert!(c.is_business_day(open));
        assert!(!c.is_business_day(closed));
    }
    let mut cal = Calendar::new("dyn", false);
    cal.add("H", d(2027, 7, 1));
    let idx = cal.to_index().unwrap();
    let agg = business_calendar::AggregateCalendar::new(vec![Arc::new(cal.clone())]).unwrap();
    check_dyn(&cal, d(2027, 7, 2), d(2027, 7, 1));
    check_dyn(&idx, d(2027, 7, 2), d(2027, 7, 1));
    check_dyn(&agg, d(2027, 7, 2), d(2027, 7, 1));

    // 5. 400-year Gregorian era leap-day boundary (`doe = 146_096`).
    assert_eq!(bc_idx.next_after(d(2000, 2, 28)), Some(d(2000, 2, 29)));
    assert_eq!(bc_idx.next_after(d(2000, 2, 29)), Some(d(2000, 3, 1)));
    assert_eq!(bc_idx.previous_before(d(2000, 3, 1)), Some(d(2000, 2, 29)));
    assert!(bc_idx.is_business_day(d(2000, 2, 29)));
}
