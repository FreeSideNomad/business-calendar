#![cfg(feature = "serde")]

use business_calendar::jiff::civil::date;
use business_calendar::{BusinessDayCalculation, Calendar, Date, HolidayDate, WeekendMask};
use serde_json::{Value, json};

fn d(year: i16, month: i8, day: i8) -> Date {
    date(year, month, day)
}

#[test]
fn a_calendar_round_trips_through_json() {
    let mut c = Calendar::new("test", true);
    c.add("New Year", d(2025, 1, 1));
    let loaded: Calendar = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(loaded.name, "test");
    assert!(loaded.is_default);
    assert_eq!(loaded.weekends(), WeekendMask::SATURDAY_SUNDAY);
    assert!(!loaded.is_business_day(d(2025, 1, 1)));
    assert!(loaded.is_business_day(d(2025, 1, 2)));
}

#[test]
fn standard_weekend_calendar_omits_weekends_key_for_wire_compatibility() {
    let mut c = Calendar::new("US", true);
    c.add("New Year", d(2026, 1, 1));

    let val = serde_json::to_value(&c).unwrap();
    let obj = val.as_object().expect("calendar serializes as JSON object");
    assert!(
        !obj.contains_key("weekends"),
        "Sat/Sun must omit weekends key"
    );
    assert_eq!(obj.get("name"), Some(&json!("US")));
    assert_eq!(obj.get("is_default"), Some(&json!(true)));
    assert_eq!(
        obj.get("holidays"),
        Some(&json!([{"description": "New Year", "value": "2026-01-01"}]))
    );

    // Legacy 0.2/0.3 payload without "weekends" deserializes with SATURDAY_SUNDAY.
    let legacy = r#"{"name":"legacy","is_default":false,"holidays":[{"description":"Holiday","value":"2026-07-03"}]}"#;
    let parsed: Calendar = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed.name, "legacy");
    assert!(!parsed.is_default);
    assert_eq!(parsed.weekends(), WeekendMask::SATURDAY_SUNDAY);
    assert!(!parsed.is_business_day(d(2026, 7, 3)));
    assert!(!parsed.is_business_day(d(2026, 7, 4))); // Sat
    assert!(parsed.is_business_day(d(2026, 7, 6))); // Mon
}

#[test]
fn non_standard_weekends_round_trip_through_json() {
    let mut il = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);
    il.add("Yom Kippur", d(2026, 9, 21));

    let val: Value = serde_json::to_value(&il).unwrap();
    assert_eq!(
        val.get("weekends"),
        Some(&json!(WeekendMask::FRIDAY_SATURDAY.bits()))
    );

    let round_tripped: Calendar = serde_json::from_value(val).unwrap();
    assert_eq!(round_tripped, il);
    assert_eq!(round_tripped.weekends(), WeekendMask::FRIDAY_SATURDAY);
    assert!(!round_tripped.is_business_day(d(2026, 9, 18))); // Friday
    assert!(!round_tripped.is_business_day(d(2026, 9, 19))); // Saturday
    assert!(round_tripped.is_business_day(d(2026, 9, 20))); // Sunday
    assert!(!round_tripped.is_business_day(d(2026, 9, 21))); // Yom Kippur

    let all_open = Calendar::new("24x7", false).with_weekends(WeekendMask::NONE);
    let json_str = serde_json::to_string(&all_open).unwrap();
    let decoded: Calendar = serde_json::from_str(&json_str).unwrap();
    assert_eq!(decoded.weekends(), WeekendMask::NONE);
    assert!(decoded.is_business_day(d(2026, 9, 19)));
}

#[test]
fn invalid_weekend_bits_are_rejected_by_deserializer() {
    for bad in [127u8, 128, 255] {
        let cal_json = json!({
            "name": "bad",
            "is_default": false,
            "weekends": bad,
            "holidays": []
        });
        assert!(
            serde_json::from_value::<Calendar>(cal_json).is_err(),
            "calendar with weekends={bad} must fail deserialization"
        );
        assert!(
            serde_json::from_value::<WeekendMask>(json!(bad)).is_err(),
            "WeekendMask with bits={bad} must fail deserialization"
        );
    }
}

#[test]
fn business_day_calculation_and_holiday_date_round_trip() {
    let variants = [
        BusinessDayCalculation::AnyDay,
        BusinessDayCalculation::PreviousBusinessDay,
        BusinessDayCalculation::NextBusinessDay,
        BusinessDayCalculation::ClosestBusinessDayOrNext,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
    ];

    for variant in variants {
        let json = serde_json::to_string(&variant).unwrap();
        let decoded: BusinessDayCalculation = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, variant);
    }

    let holiday = HolidayDate {
        description: "Good Friday".to_string(),
        value: d(2026, 4, 3),
    };
    let json = serde_json::to_string(&holiday).unwrap();
    let decoded: HolidayDate = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, holiday);
}
