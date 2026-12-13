use std::sync::Arc;

use business_calendar::jiff::civil::date;
use business_calendar::{
    AggregateCalendar, BusinessDayCalculation, BusinessDayCalculator, Calendar, CalendarError,
    CalendarIndex, Date, Weekday, WeekendMask,
};

fn d(year: i16, month: i8, day: i8) -> Date {
    date(year, month, day)
}

#[test]
fn combine_rejects_empty_and_all_seven_closed_weekdays() {
    assert_eq!(
        Calendar::combine("empty", false, &[]),
        Err(CalendarError::EmptyAggregate)
    );

    let mon_to_thu = Calendar::new("A", true).with_weekends(
        WeekendMask::new([
            Weekday::Monday,
            Weekday::Tuesday,
            Weekday::Wednesday,
            Weekday::Thursday,
        ])
        .unwrap(),
    );
    let fri_to_sun = Calendar::new("B", true).with_weekends(
        WeekendMask::new([Weekday::Friday, Weekday::Saturday, Weekday::Sunday]).unwrap(),
    );

    assert_eq!(
        Calendar::combine("impossible", false, &[&mon_to_thu, &fri_to_sun]),
        Err(CalendarError::InvalidWeekendMask(0x7f))
    );
}

#[test]
fn combine_unions_holidays_masks_and_ignores_constituent_is_default() {
    let mut us = Calendar::new("US", true);
    us.add("New Year", d(2026, 1, 1)).add("MLK", d(2026, 1, 19));

    let mut il = Calendar::new("IL", true).with_weekends(WeekendMask::FRIDAY_SATURDAY);
    il.add("New Year", d(2026, 1, 1))
        .add("Purim", d(2026, 3, 3));

    let joint = Calendar::combine("US+IL", false, &[&us, &il]).expect("valid combined calendar");
    assert_eq!(joint.name, "US+IL");
    assert!(
        !joint.is_default,
        "must use provided is_default, not constituents"
    );

    let expected_mask = WeekendMask::SATURDAY_SUNDAY
        .union(WeekendMask::FRIDAY_SATURDAY)
        .unwrap();
    assert_eq!(joint.weekends(), expected_mask);

    // Fri/Sat/Sun are closed; Mon-Thu are open unless a holiday in either calendar.
    assert!(!joint.is_business_day(d(2026, 1, 1))); // Holiday
    assert!(!joint.is_business_day(d(2026, 1, 2))); // Friday (IL)
    assert!(!joint.is_business_day(d(2026, 1, 3))); // Saturday
    assert!(!joint.is_business_day(d(2026, 1, 4))); // Sunday (US)
    assert!(joint.is_business_day(d(2026, 1, 5))); // Monday
    assert!(!joint.is_business_day(d(2026, 1, 19))); // MLK (US)
    assert!(!joint.is_business_day(d(2026, 3, 3))); // Purim (IL)
}

#[test]
fn aggregate_rejects_empty_and_disjoint_calculators() {
    assert!(matches!(
        AggregateCalendar::new(vec![]),
        Err(CalendarError::EmptyAggregate)
    ));
    assert!(matches!(
        AggregateCalendar::from_indexes(&[]),
        Err(CalendarError::EmptyAggregate)
    ));
    assert!(matches!(
        CalendarIndex::intersection(&[]),
        Err(CalendarError::EmptyAggregate)
    ));

    struct EvenDays;
    impl BusinessDayCalculator for EvenDays {
        fn is_business_day(&self, dt: Date) -> bool {
            dt.day() % 2 == 0
        }
    }

    struct OddDays;
    impl BusinessDayCalculator for OddDays {
        fn is_business_day(&self, dt: Date) -> bool {
            dt.day() % 2 != 0
        }
    }

    let agg_disjoint = AggregateCalendar::new(vec![Arc::new(EvenDays), Arc::new(OddDays)]).unwrap();
    assert_eq!(
        agg_disjoint.try_get_calculated_business_day(
            d(2026, 1, 1),
            BusinessDayCalculation::ClosestBusinessDayOrNext,
        ),
        Err(CalendarError::NoBusinessDay)
    );

    let even_idx = CalendarIndex::from_predicate(|dt| dt.day() % 2 == 0);
    let odd_idx = CalendarIndex::from_predicate(|dt| dt.day() % 2 != 0);
    let dyn_agg = AggregateCalendar::from_indexes(&[even_idx.clone(), odd_idx.clone()]).unwrap();
    assert_eq!(
        dyn_agg.try_get_calculated_business_day(
            d(2026, 1, 1),
            BusinessDayCalculation::ClosestBusinessDayOrNext,
        ),
        Err(CalendarError::NoBusinessDay)
    );
    let inter_dyn = CalendarIndex::intersection(&[even_idx, odd_idx]).unwrap();
    assert_eq!(
        inter_dyn.try_get_calculated_business_day(
            d(2026, 1, 1),
            BusinessDayCalculation::ClosestBusinessDayOrNext,
        ),
        Err(CalendarError::NoBusinessDay)
    );
}

#[test]
fn joint_calendar_solves_interleaved_gap_where_sequential_adjustment_fails() {
    use BusinessDayCalculation::*;

    // A closed Mon & Wed (open Tue, Thu, Fri, ...).
    let a = Calendar::new("A", false)
        .with_weekends(WeekendMask::new([Weekday::Monday, Weekday::Wednesday]).unwrap());
    // B closed Tue (open Mon, Wed, Thu, Fri, ...).
    let b = Calendar::new("B", false).with_weekends(WeekendMask::new([Weekday::Tuesday]).unwrap());

    let mon = d(2026, 1, 5);
    assert_eq!(mon.weekday(), Weekday::Monday);

    // Sequential adjustment fails: A moves Mon -> Tue, then B moves Tue -> Wed (closed in A!).
    let seq_next = b
        .try_get_next_business_day(a.try_get_next_business_day(mon).unwrap())
        .unwrap();
    assert_eq!(seq_next, d(2026, 1, 7));
    assert!(!a.is_business_day(seq_next));

    // Joint calendar closes Mon, Tue, Wed -> NextBusinessDay from Mon must be Thu Jan 8!
    let combined = Calendar::combine("A+B", false, &[&a, &b]).unwrap();
    let agg = AggregateCalendar::new(vec![Arc::new(a), Arc::new(b)]).unwrap();

    assert_eq!(combined.try_get_next_business_day(mon), Ok(d(2026, 1, 8)));
    assert_eq!(agg.try_get_next_business_day(mon), Ok(d(2026, 1, 8)));
    assert_eq!(
        agg.try_get_calculated_business_day(mon, NextBusinessDay),
        Ok(d(2026, 1, 8))
    );
    assert_eq!(
        agg.try_get_calculated_business_day(mon, PreviousBusinessDay),
        Ok(d(2026, 1, 4)) // Sunday Jan 4 is open in both A and B!
    );
    // Mon Jan 5 is 1 day from Sun Jan 4 and 3 days from Thu Jan 8.
    assert_eq!(
        agg.try_get_calculated_business_day(mon, ClosestBusinessDayOrNext),
        Ok(d(2026, 1, 4))
    );
    // Tue Jan 6 is 2 days from Sun Jan 4 and 2 days from Thu Jan 8 -> tie goes to Thu Jan 8!
    assert_eq!(
        agg.try_get_calculated_business_day(d(2026, 1, 6), ClosestBusinessDayOrNext),
        Ok(d(2026, 1, 8))
    );
}

#[test]
fn combine_aggregate_and_intersection_agree_across_all_modes() {
    let mut c1 = Calendar::new("C1", true);
    c1.add("Jan1", d(2026, 1, 1))
        .add("May1", d(2026, 5, 1))
        .add("Jul3", d(2026, 7, 3));

    let mut c2 = Calendar::new("C2", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
    c2.add("Jan1", d(2026, 1, 1))
        .add("Apr2", d(2026, 4, 2))
        .add("Sep21", d(2026, 9, 21));

    let mut c3 = Calendar::new("C3", false);
    c3.add("Dec25", d(2026, 12, 25)).add("May4", d(2026, 5, 4));

    let combined = Calendar::combine("Joint", false, &[&c1, &c2, &c3]).unwrap();
    let combined_idx = combined.to_index().unwrap();

    let agg_new = AggregateCalendar::new(vec![
        Arc::new(c1.clone()),
        Arc::new(c2.clone()),
        Arc::new(c3.clone()),
    ])
    .unwrap();
    let agg_rev = AggregateCalendar::new(vec![
        Arc::new(c3.clone()),
        Arc::new(c1.clone()),
        Arc::new(c2.clone()),
    ])
    .unwrap();

    let indexes = vec![
        c1.to_index().unwrap(),
        c2.to_index().unwrap(),
        c3.to_index().unwrap(),
    ];
    let agg_from_indexes = AggregateCalendar::from_indexes(&indexes).unwrap();
    let intersected = CalendarIndex::intersection(&indexes).unwrap();

    assert_eq!(agg_new.fingerprint(), agg_rev.fingerprint());
    assert_eq!(combined_idx.fingerprint(), agg_from_indexes.fingerprint());
    assert_eq!(combined_idx.fingerprint(), intersected.fingerprint());
    assert_eq!(
        agg_new.to_index().unwrap().fingerprint(),
        agg_new.fingerprint()
    );

    let modes = [
        BusinessDayCalculation::AnyDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ];

    let mut cursor = d(2026, 1, 1);
    while cursor <= d(2026, 12, 31) {
        let open = combined.is_business_day(cursor);
        assert_eq!(open, combined_idx.is_business_day(cursor));
        assert_eq!(open, agg_new.is_business_day(cursor));
        assert_eq!(open, agg_from_indexes.is_business_day(cursor));
        assert_eq!(open, intersected.is_business_day(cursor));

        assert_eq!(
            combined.try_get_previous_business_day(cursor),
            agg_new.try_get_previous_business_day(cursor)
        );
        assert_eq!(
            combined.try_get_next_business_day(cursor),
            agg_new.try_get_next_business_day(cursor)
        );

        for mode in modes {
            let expected = combined.try_get_calculated_business_day(cursor, mode);
            assert_eq!(
                combined_idx.try_get_calculated_business_day(cursor, mode),
                expected,
                "{cursor} {mode:?}"
            );
            assert_eq!(
                agg_new.try_get_calculated_business_day(cursor, mode),
                expected,
                "{cursor} {mode:?}"
            );
            assert_eq!(
                agg_from_indexes.try_get_calculated_business_day(cursor, mode),
                expected,
                "{cursor} {mode:?}"
            );
            assert_eq!(
                intersected.try_get_calculated_business_day(cursor, mode),
                expected,
                "{cursor} {mode:?}"
            );
        }

        cursor = cursor.tomorrow().unwrap();
    }
}

#[test]
fn aggregate_supports_heterogeneous_calculators_and_send_sync() {
    fn assert_send_sync_debug<T: Send + Sync + std::fmt::Debug + Clone>(_: &T) {}

    struct ExcludeDay15;
    impl BusinessDayCalculator for ExcludeDay15 {
        fn is_business_day(&self, dt: Date) -> bool {
            dt.day() != 15
        }
    }

    let cal = Calendar::new("base", true);
    let idx = CalendarIndex::from_predicate(|dt| dt.month() != 8 || dt.day() != 10);

    let agg =
        AggregateCalendar::new(vec![Arc::new(cal), Arc::new(idx), Arc::new(ExcludeDay15)]).unwrap();
    assert_send_sync_debug(&agg);

    assert!(!agg.is_business_day(d(2026, 4, 15)));
    assert!(!agg.is_business_day(d(2026, 8, 10)));
    assert!(agg.is_business_day(d(2026, 8, 11)));

    // Exercise Dynamic + Weekly-with-holidays & custom-weekend intersection directly.
    let mut il = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
    il.add("Passover", d(2026, 4, 2));
    let il_idx = il.to_index().unwrap();
    let mixed = CalendarIndex::intersection(&[
        CalendarIndex::from_predicate(|dt| dt.month() != 8 || dt.day() != 10),
        il_idx,
    ])
    .unwrap();
    assert!(!mixed.is_business_day(d(2026, 4, 2))); // IL holiday in bitmap intersection
    assert!(!mixed.is_business_day(d(2026, 4, 3))); // IL Friday weekend
    assert!(!mixed.is_business_day(d(2026, 8, 10))); // Predicate closed
    assert!(mixed.is_business_day(d(2026, 4, 5))); // Sunday open in IL
}
