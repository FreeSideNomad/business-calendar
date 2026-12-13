use std::sync::Arc;

use business_calendar::jiff::ToSpan;
use business_calendar::jiff::civil::date;
use business_calendar::{
    AggregateCalendar, BusinessDayCalculation, Calendar, CalendarError, CalendarIndex, Date,
    WeekendMask,
};
use proptest::prelude::*;

fn d(year: i16, month: i8, day: i8) -> Date {
    date(year, month, day)
}

fn arb_weekend_mask() -> impl Strategy<Value = WeekendMask> {
    (0u8..0x7f).prop_map(|bits| WeekendMask::from_bits(bits).unwrap())
}

fn arb_calculation() -> impl Strategy<Value = BusinessDayCalculation> {
    prop_oneof![
        Just(BusinessDayCalculation::AnyDay),
        Just(BusinessDayCalculation::PreviousBusinessDay),
        Just(BusinessDayCalculation::NextBusinessDay),
        Just(BusinessDayCalculation::ClosestBusinessDayOrNext),
        Just(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious),
    ]
}

fn arb_date_in_window() -> impl Strategy<Value = Date> {
    (0i64..150).prop_map(|offset| d(2026, 1, 1).checked_add(offset.days()).unwrap())
}

fn arb_holiday_offsets() -> impl Strategy<Value = Vec<i64>> {
    proptest::collection::vec(-30i64..180, 0..35)
}

fn build_calendar(name: &str, mask: WeekendMask, offsets: &[i64]) -> Calendar {
    let base = d(2026, 1, 1);
    let mut cal = Calendar::new(name, false).with_weekends(mask);
    for (i, &off) in offsets.iter().enumerate() {
        cal.add(&format!("H{i}"), base.checked_add(off.days()).unwrap());
    }
    cal
}

fn month_has_open_day(cal: &Calendar, dt: Date) -> bool {
    let mut cur = dt.first_of_month();
    let end = dt.last_of_month();
    while cur <= end {
        if cal.is_business_day(cur) {
            return true;
        }
        cur = cur.tomorrow().unwrap();
    }
    false
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn prop_bounds_idempotency_and_validity(
        mask in arb_weekend_mask(),
        holidays in arb_holiday_offsets(),
        probe in arb_date_in_window(),
        mode in arb_calculation(),
    ) {
        let cal = build_calendar("prop", mask, &holidays);
        let idx = cal.to_index().unwrap();

        let prev = cal.try_get_previous_business_day(probe).unwrap();
        let next = cal.try_get_next_business_day(probe).unwrap();
        prop_assert!(cal.is_business_day(prev));
        prop_assert!(cal.is_business_day(next));
        prop_assert!(prev <= probe);
        prop_assert!(probe <= next);
        prop_assert_eq!(idx.try_get_previous_business_day(probe), Ok(prev));
        prop_assert_eq!(idx.try_get_next_business_day(probe), Ok(next));

        match cal.try_get_calculated_business_day(probe, mode) {
            Ok(adj) => {
                prop_assert_eq!(idx.try_get_calculated_business_day(probe, mode), Ok(adj));
                if mode != BusinessDayCalculation::AnyDay {
                    prop_assert!(cal.is_business_day(adj));
                }
                // Idempotency
                prop_assert_eq!(cal.try_get_calculated_business_day(adj, mode), Ok(adj));
                prop_assert_eq!(idx.try_get_calculated_business_day(adj, mode), Ok(adj));
            }
            Err(CalendarError::NoBusinessDayInMonth { year, month }) => {
                prop_assert_eq!(mode, BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious);
                prop_assert_eq!(year, probe.year());
                prop_assert_eq!(month, probe.month());
                prop_assert!(!month_has_open_day(&cal, probe));
            }
            Err(other) => prop_assert!(false, "unexpected error: {:?}", other),
        }
    }

    #[test]
    fn prop_monotonicity_for_all_five_conventions(
        mask in arb_weekend_mask(),
        holidays in arb_holiday_offsets(),
        d1 in arb_date_in_window(),
        d2 in arb_date_in_window(),
        mode in arb_calculation(),
    ) {
        let cal = build_calendar("mono", mask, &holidays);
        let idx = cal.to_index().unwrap();
        let (u1, u2) = if d1 <= d2 { (d1, d2) } else { (d2, d1) };

        if let (Ok(v1), Ok(v2)) = (
            idx.try_get_calculated_business_day(u1, mode),
            idx.try_get_calculated_business_day(u2, mode),
        ) {
            prop_assert!(v1 <= v2, "{} -> {}, {} -> {} under {:?}", u1, v1, u2, v2, mode);
        }
    }

    #[test]
    fn prop_nominal_range_exact_inverse_equivalence(
        mask in arb_weekend_mask(),
        holidays in arb_holiday_offsets(),
        mode in arb_calculation(),
    ) {
        let cal = build_calendar("range", mask, &holidays);
        let idx = cal.to_index().unwrap();

        // Forward: every calculated Ok(v) must lie inside nominal_range(v, mode).
        let mut u = d(2026, 1, 1);
        while u <= d(2026, 3, 31) {
            if let Ok(v) = idx.try_get_calculated_business_day(u, mode) {
                let range = idx.nominal_range(v, mode);
                prop_assert!(range.is_some(), "missing nominal_range for {} ({:?})", v, mode);
                let r = range.unwrap();
                prop_assert!(
                    r.contains(&u),
                    "nominal_range({}, {:?}) = {:?} does not contain {}",
                    v,
                    mode,
                    r,
                    u
                );
            }
            u = u.tomorrow().unwrap();
        }

        // Reverse & maximality: every date in nominal_range(v, mode) maps to v,
        // and neighbors outside the range do not.
        let mut v = d(2025, 12, 15);
        while v <= d(2026, 4, 15) {
            if idx.is_business_day(v) || mode == BusinessDayCalculation::AnyDay {
                let r = idx.nominal_range(v, mode).unwrap();
                prop_assert!(r.contains(&v));
                let mut cur = *r.start();
                while cur <= *r.end() {
                    prop_assert_eq!(
                        idx.try_get_calculated_business_day(cur, mode),
                        Ok(v),
                        "cur={} inside nominal_range({}, {:?})={:?}",
                        cur,
                        v,
                        mode,
                        r
                    );
                    cur = cur.tomorrow().unwrap();
                }
                if let Ok(before) = r.start().yesterday() {
                    prop_assert_ne!(idx.try_get_calculated_business_day(before, mode), Ok(v));
                }
                if let Ok(after) = r.end().tomorrow() {
                    prop_assert_ne!(idx.try_get_calculated_business_day(after, mode), Ok(v));
                }
            } else {
                prop_assert_eq!(idx.nominal_range(v, mode), None);
            }
            v = v.tomorrow().unwrap();
        }
    }

    #[test]
    fn prop_combine_aggregate_intersection_parity_commutativity_associativity(
        m1 in arb_weekend_mask(),
        m2 in arb_weekend_mask(),
        m3 in arb_weekend_mask(),
        h1 in arb_holiday_offsets(),
        h2 in arb_holiday_offsets(),
        h3 in arb_holiday_offsets(),
        probe in arb_date_in_window(),
        mode in arb_calculation(),
    ) {
        let c1 = build_calendar("C1", m1, &h1);
        let c2 = build_calendar("C2", m2, &h2);
        let c3 = build_calendar("C3", m3, &h3);

        // Pairwise parity + commutativity (C1+C2 vs C2+C1).
        match m1.union(m2) {
            Err(CalendarError::InvalidWeekendMask(0x7f)) => {
                prop_assert_eq!(
                    Calendar::combine("12", false, &[&c1, &c2]),
                    Err(CalendarError::InvalidWeekendMask(0x7f))
                );
                let i1 = c1.to_index().unwrap();
                let i2 = c2.to_index().unwrap();
                prop_assert_eq!(
                    AggregateCalendar::from_indexes(&[i1.clone(), i2.clone()]).unwrap_err(),
                    CalendarError::NoBusinessDay
                );
                prop_assert_eq!(
                    CalendarIndex::intersection(&[i1, i2]).unwrap_err(),
                    CalendarError::NoBusinessDay
                );
                let agg_disjoint = AggregateCalendar::new(vec![
                    Arc::new(c1.clone()),
                    Arc::new(c2.clone()),
                ])
                .unwrap();
                for off in 0..7i64 {
                    prop_assert!(!agg_disjoint.is_business_day(probe.checked_add(off.days()).unwrap()));
                }
            }
            Err(e) => prop_assert!(false, "unexpected union err: {:?}", e),
            Ok(_) => {
                let comb12 = Calendar::combine("12", false, &[&c1, &c2]).unwrap();
                let comb21 = Calendar::combine("21", false, &[&c2, &c1]).unwrap();
                let idx12 = comb12.to_index().unwrap();
                let idx21 = comb21.to_index().unwrap();

                let agg12 = AggregateCalendar::new(vec![
                    Arc::new(c1.clone()),
                    Arc::new(c2.clone()),
                ])
                .unwrap();
                let agg21 = AggregateCalendar::new(vec![
                    Arc::new(c2.clone()),
                    Arc::new(c1.clone()),
                ])
                .unwrap();
                let i1 = c1.to_index().unwrap();
                let i2 = c2.to_index().unwrap();
                let agg_idx = AggregateCalendar::from_indexes(&[i1.clone(), i2.clone()]).unwrap();
                let inter = CalendarIndex::intersection(&[i1, i2]).unwrap();

                prop_assert_eq!(idx12.fingerprint(), idx21.fingerprint());
                prop_assert_eq!(agg12.fingerprint(), agg21.fingerprint());
                prop_assert_eq!(idx12.fingerprint(), agg_idx.fingerprint());
                prop_assert_eq!(idx12.fingerprint(), inter.fingerprint());

                let expected = comb12.try_get_calculated_business_day(probe, mode);
                prop_assert_eq!(comb21.try_get_calculated_business_day(probe, mode), expected.clone());
                prop_assert_eq!(agg12.try_get_calculated_business_day(probe, mode), expected.clone());
                prop_assert_eq!(agg_idx.try_get_calculated_business_day(probe, mode), expected.clone());
                prop_assert_eq!(inter.try_get_calculated_business_day(probe, mode), expected);
            }
        }

        // Associativity: ((C1 + C2) + C3) == (C1 + (C2 + C3)).
        if let (Ok(m12), Ok(m23)) = (m1.union(m2), m2.union(m3))
            && m12.union(m3).is_ok()
            && m1.union(m23).is_ok()
        {
                let c12 = Calendar::combine("12", false, &[&c1, &c2]).unwrap();
                let left = Calendar::combine("L", false, &[&c12, &c3]).unwrap();

                let c23 = Calendar::combine("23", false, &[&c2, &c3]).unwrap();
                let right = Calendar::combine("R", false, &[&c1, &c23]).unwrap();

                prop_assert_eq!(
                    left.to_index().unwrap().fingerprint(),
                    right.to_index().unwrap().fingerprint()
                );
            prop_assert_eq!(
                left.try_get_calculated_business_day(probe, mode),
                right.try_get_calculated_business_day(probe, mode)
            );
        }
    }
}
