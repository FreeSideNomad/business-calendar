mod oecd;

use std::collections::HashSet;
use std::sync::Arc;

use business_calendar::jiff::civil::date;
use business_calendar::{
    AggregateCalendar, BusinessDayCalculation, Calendar, CalendarIndex, Date, Weekday, WeekendMask,
};

use oecd::{OECD_CODES, build_all_oecd_calendars, build_calendar};

fn d(year: i16, month: i8, day: i8) -> Date {
    date(year, month, day)
}

fn assert_combine_and_aggregate_match(name: &str, calendars: &[Calendar]) {
    let refs: Vec<&Calendar> = calendars.iter().collect();
    let combined = Calendar::combine(name, false, &refs).expect("combined calendar");
    let combined_idx = combined.to_index().expect("combined index");

    let arcs = calendars
        .iter()
        .cloned()
        .map(|c| Arc::new(c) as Arc<dyn business_calendar::BusinessDayCalculator>)
        .collect();
    let agg = AggregateCalendar::new(arcs).expect("aggregate calendar");

    let indexes: Vec<CalendarIndex> = calendars.iter().map(|c| c.to_index().unwrap()).collect();
    let agg_idx = AggregateCalendar::from_indexes(&indexes).expect("aggregate from indexes");

    assert_eq!(combined_idx.fingerprint(), agg.fingerprint(), "{name}");
    assert_eq!(combined_idx.fingerprint(), agg_idx.fingerprint(), "{name}");

    let modes = [
        BusinessDayCalculation::AnyDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ];

    let mut cur = d(2026, 1, 1);
    while cur <= d(2027, 12, 31) {
        let is_open = combined.is_business_day(cur);
        assert_eq!(is_open, agg.is_business_day(cur), "{name} {cur}");
        assert_eq!(is_open, agg_idx.is_business_day(cur), "{name} {cur}");
        assert_eq!(
            combined.try_get_previous_business_day(cur),
            agg.try_get_previous_business_day(cur),
            "{name} prev {cur}"
        );
        assert_eq!(
            combined.try_get_next_business_day(cur),
            agg.try_get_next_business_day(cur),
            "{name} next {cur}"
        );

        for mode in modes {
            let expected = combined.try_get_calculated_business_day(cur, mode);
            assert_eq!(
                agg.try_get_calculated_business_day(cur, mode),
                expected,
                "{name} {cur} {mode:?}"
            );
            assert_eq!(
                agg_idx.try_get_calculated_business_day(cur, mode),
                expected,
                "{name} idx {cur} {mode:?}"
            );
        }
        cur = cur.tomorrow().unwrap();
    }
}

#[test]
fn all_38_oecd_calendars_compile_with_order_independent_fingerprints_and_month_end_rules() {
    let all = build_all_oecd_calendars();
    assert_eq!(all.len(), 38);

    let unique_codes: HashSet<&str> = OECD_CODES.iter().copied().collect();
    assert_eq!(unique_codes.len(), 38);

    let modes = [
        BusinessDayCalculation::AnyDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ];

    for (code, cal) in &all {
        let idx = cal.to_index().unwrap_or_else(|e| panic!("{code}: {e}"));
        let fp = idx.fingerprint();
        assert_ne!(fp, 0, "{code} fingerprint must be non-zero");

        // Reversed insertion order + changed descriptions must produce identical fingerprint.
        let mut shuffled = Calendar::new("shuffled", !cal.is_default).with_weekends(cal.weekends());
        for (i, h) in cal.holidays().iter().rev().enumerate() {
            shuffled.add(&format!("H-{i}"), h.value);
        }
        assert_eq!(
            shuffled.to_index().unwrap().fingerprint(),
            fp,
            "{code} fingerprint must ignore order and descriptions"
        );

        // New Year's Day 2026 (Thu Jan 1) is closed in every OECD country except Israel.
        if *code == "IL" {
            assert_eq!(cal.weekends(), WeekendMask::FRIDAY_SATURDAY);
            assert!(idx.is_business_day(d(2026, 1, 1)));
            // Month-end Fri 2026-07-31 is closed in IL -> Modified Following rolls back to Thu 2026-07-30.
            assert_eq!(
                idx.try_get_calculated_business_day(
                    d(2026, 7, 31),
                    BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
                ),
                Ok(d(2026, 7, 30))
            );
            // Month-end Sat 2026-10-31 (and Fri 2026-10-30) -> rolls back to Thu 2026-10-29.
            assert_eq!(
                idx.try_get_calculated_business_day(
                    d(2026, 10, 31),
                    BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
                ),
                Ok(d(2026, 10, 29))
            );
            // Sun 2026-05-31 is open in IL.
            assert!(idx.is_business_day(d(2026, 5, 31)));
        } else {
            assert_eq!(cal.weekends(), WeekendMask::SATURDAY_SUNDAY);
            assert!(!idx.is_business_day(d(2026, 1, 1)), "{code} Jan 1 2026");
            // Month-end Sat 2026-10-31 -> Modified Following rolls back to Fri 2026-10-30.
            assert_eq!(
                idx.try_get_calculated_business_day(
                    d(2026, 10, 31),
                    BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
                ),
                Ok(d(2026, 10, 30)),
                "{code} Oct 31 2026"
            );
            // Month-end Sun 2026-05-31 -> Modified Following rolls back to Fri 2026-05-29.
            assert_eq!(
                idx.try_get_calculated_business_day(
                    d(2026, 5, 31),
                    BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
                ),
                Ok(d(2026, 5, 29)),
                "{code} May 31 2026"
            );
        }

        // Verify all 5 calculation modes produce valid open business days over sample dates.
        for probe in [
            d(2026, 1, 1),
            d(2026, 4, 3),
            d(2026, 5, 1),
            d(2026, 7, 31),
            d(2026, 10, 31),
            d(2026, 12, 25),
            d(2027, 1, 1),
            d(2027, 7, 31),
            d(2027, 12, 31),
        ] {
            for mode in modes {
                let res = idx
                    .try_get_calculated_business_day(probe, mode)
                    .unwrap_or_else(|e| panic!("{code} {probe} {mode:?}: {e}"));
                if mode != BusinessDayCalculation::AnyDay {
                    assert!(idx.is_business_day(res), "{code} {probe} {mode:?} -> {res}");
                }
            }
        }
    }
}

#[test]
fn cross_border_us_plus_ca() {
    use BusinessDayCalculation::*;

    let us = build_calendar("US");
    let ca = build_calendar("CA");
    assert_combine_and_aggregate_match("US+CA", &[us.clone(), ca.clone()]);

    let joint = Calendar::combine("US+CA", false, &[&us, &ca]).unwrap();
    // Canada Day Wed Jul 1, 2026 + US Independence Day Observed Fri Jul 3, 2026.
    assert!(!joint.is_business_day(d(2026, 7, 1)));
    assert!(joint.is_business_day(d(2026, 7, 2)));
    assert!(!joint.is_business_day(d(2026, 7, 3)));
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 7, 3), NextBusinessDay),
        Ok(d(2026, 7, 6))
    );
    // Boxing Day Observed Mon Dec 28, 2026 (CA).
    assert!(!joint.is_business_day(d(2026, 12, 25)));
    assert!(!joint.is_business_day(d(2026, 12, 28)));
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 12, 25), NextBusinessDay),
        Ok(d(2026, 12, 29))
    );
}

#[test]
fn cross_border_us_plus_il_has_three_day_weekend_and_holiday_overlaps() {
    use BusinessDayCalculation::*;

    let us = build_calendar("US");
    let il = build_calendar("IL");
    assert_combine_and_aggregate_match("US+IL", &[us.clone(), il.clone()]);

    let joint = Calendar::combine("US+IL", false, &[&us, &il]).unwrap();
    assert_eq!(
        joint.weekends(),
        WeekendMask::new([Weekday::Friday, Weekday::Saturday, Weekday::Sunday]).unwrap()
    );

    // Fri Jul 31, 2026 is closed in IL -> Modified Following rolls back to Thu Jul 30.
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 7, 31), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2026, 7, 30))
    );
    // Sat Oct 31, 2026 -> Fri Oct 30 is also closed -> Modified Following rolls back to Thu Oct 29.
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 10, 31), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2026, 10, 29))
    );
    // Passover I (Thu Apr 2, 2026) + Fri/Sat/Sun weekend -> Thu Apr 2 moves to Mon Apr 6.
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 4, 2), NextBusinessDay),
        Ok(d(2026, 4, 6))
    );
    // Labor Day (Mon Sep 7, 2026, US) after Fri-Sun weekend -> Fri Sep 4 moves to Tue Sep 8.
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 9, 4), NextBusinessDay),
        Ok(d(2026, 9, 8))
    );
    // Yom Kippur (Mon Sep 21, 2026, IL) -> moves to Tue Sep 22.
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 9, 21), NextBusinessDay),
        Ok(d(2026, 9, 22))
    );
}

#[test]
fn cross_border_gb_de_fr_easter_block() {
    use BusinessDayCalculation::*;

    let gb = build_calendar("GB");
    let de = build_calendar("DE");
    let fr = build_calendar("FR");
    assert_combine_and_aggregate_match("GB+DE+FR", &[gb.clone(), de.clone(), fr.clone()]);

    let joint = Calendar::combine("GB+DE+FR", false, &[&gb, &de, &fr]).unwrap();
    // 2026 Easter 4-day block: Apr 3 (Good Friday) .. Apr 6 (Easter Monday).
    for day in 3..=6 {
        assert!(!joint.is_business_day(d(2026, 4, day)));
    }
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 4, 3), PreviousBusinessDay),
        Ok(d(2026, 4, 2))
    );
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 4, 3), NextBusinessDay),
        Ok(d(2026, 4, 7))
    );
    // 2027 Easter 4-day block: Mar 26 .. Mar 29.
    for day in 26..=29 {
        assert!(!joint.is_business_day(d(2027, 3, day)));
    }
    assert_eq!(
        joint.try_get_calculated_business_day(d(2027, 3, 27), NextBusinessDay),
        Ok(d(2027, 3, 30))
    );
}

#[test]
fn cross_border_us_ca_jp_de_may_2026_six_day_closure() {
    use BusinessDayCalculation::*;

    let us = build_calendar("US");
    let ca = build_calendar("CA");
    let jp = build_calendar("JP");
    let de = build_calendar("DE");
    assert_combine_and_aggregate_match(
        "US+CA+JP+DE",
        &[us.clone(), ca.clone(), jp.clone(), de.clone()],
    );

    let joint = Calendar::combine("US+CA+JP+DE", false, &[&us, &ca, &jp, &de]).unwrap();
    // May 1 (DE Labour Day), May 2-3 (weekend), May 4-6 (JP Golden Week).
    for day in 1..=6 {
        assert!(
            !joint.is_business_day(d(2026, 5, day)),
            "2026-05-{day:02} must be closed"
        );
    }
    assert!(joint.is_business_day(d(2026, 4, 30)));
    assert!(joint.is_business_day(d(2026, 5, 7)));

    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 5, 1), NextBusinessDay),
        Ok(d(2026, 5, 7))
    );
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 5, 1), ClosestBusinessDayOrNext),
        Ok(d(2026, 4, 30))
    );
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 5, 4), ClosestBusinessDayOrNext),
        Ok(d(2026, 5, 7))
    );
    assert_eq!(
        joint.try_get_calculated_business_day(d(2026, 5, 1), NextBusinessDayThisMonthOrPrevious),
        Ok(d(2026, 5, 7))
    );
}

#[test]
fn all_38_oecd_joint_calendar_stress_and_nominal_range_inverse_in_2027() {
    let all: Vec<Calendar> = build_all_oecd_calendars()
        .into_iter()
        .map(|(_, c)| c)
        .collect();
    let refs: Vec<&Calendar> = all.iter().collect();
    let combined = Calendar::combine("OECD-38", false, &refs).unwrap();
    let combined_idx = combined.to_index().unwrap();

    let indexes: Vec<CalendarIndex> = all.iter().map(|c| c.to_index().unwrap()).collect();
    let agg = AggregateCalendar::from_indexes(&indexes).unwrap();
    let agg_idx = agg.to_index().unwrap();

    assert_eq!(combined_idx.fingerprint(), agg.fingerprint());
    assert_eq!(combined_idx.fingerprint(), agg_idx.fingerprint());

    let modes = [
        BusinessDayCalculation::AnyDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ];

    // Verify zero panics and parity across 2026-2027.
    let mut open_2027_count = 0usize;
    let mut cur = d(2026, 1, 1);
    while cur <= d(2027, 12, 31) {
        let open = agg.is_business_day(cur);
        assert_eq!(open, combined.is_business_day(cur));
        if open && cur.year() == 2027 {
            open_2027_count += 1;
        }
        // Fri, Sat, Sun must all be closed because IL + Sat/Sun OECD members are present.
        if matches!(
            cur.weekday(),
            Weekday::Friday | Weekday::Saturday | Weekday::Sunday
        ) {
            assert!(!open, "joint weekend {cur} must be closed");
        }
        for mode in modes {
            assert_eq!(
                agg.try_get_calculated_business_day(cur, mode),
                combined_idx.try_get_calculated_business_day(cur, mode),
                "{cur} {mode:?}"
            );
        }
        cur = cur.tomorrow().unwrap();
    }
    assert!(
        open_2027_count > 100,
        "unexpectedly few joint open days: {open_2027_count}"
    );

    // Verify nominal_range exact inverse correctness on all open dates in 2027 across all 5 modes.
    let mut v = d(2027, 1, 1);
    while v <= d(2027, 12, 31) {
        if agg_idx.is_business_day(v) {
            for mode in modes {
                let range = agg_idx
                    .nominal_range(v, mode)
                    .unwrap_or_else(|| panic!("open date {v} missing nominal_range for {mode:?}"));
                assert!(
                    range.contains(&v),
                    "nominal_range for open {v} under {mode:?} must contain {v}: {range:?}"
                );
                let mut u = *range.start();
                while u <= *range.end() {
                    assert_eq!(
                        agg_idx.try_get_calculated_business_day(u, mode),
                        Ok(v),
                        "nominal_range({v}, {mode:?}) contains {u}, but calc({u}) != {v}"
                    );
                    u = u.tomorrow().unwrap();
                }
                if let Ok(before) = range.start().yesterday() {
                    assert_ne!(
                        agg_idx.try_get_calculated_business_day(before, mode),
                        Ok(v),
                        "nominal_range({v}, {mode:?}) left bound too narrow at {before}"
                    );
                }
                if let Ok(after) = range.end().tomorrow() {
                    assert_ne!(
                        agg_idx.try_get_calculated_business_day(after, mode),
                        Ok(v),
                        "nominal_range({v}, {mode:?}) right bound too narrow at {after}"
                    );
                }
            }
        } else {
            for mode in &modes[1..] {
                assert_eq!(agg_idx.nominal_range(v, *mode), None);
            }
        }
        v = v.tomorrow().unwrap();
    }
}
