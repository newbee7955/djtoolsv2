use chrono::Utc;
use dj_devtools_engine::run;

fn time(action: &str, input: &str, extra: &str) -> String {
    run(action, input, extra, None).unwrap_or_else(|e| panic!("{action}({input},{extra}) {e}"))
}

#[test]
fn current_time_is_reported_at_both_precisions() {
    let before = Utc::now().timestamp_millis();
    let result = time("time-now", "", "");
    let after = Utc::now().timestamp_millis();
    let millis = result
        .lines()
        .find_map(|line| line.strip_prefix("毫秒  "))
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert!((before..=after).contains(&millis));
    assert!(result.contains(&format!("秒  {}", millis / 1000)));
    for action in ["timestamp-to-date", "date-to-timestamp"] {
        assert!(time(action, "", "").contains("本地时间"));
    }
}

#[test]
fn timestamp_handles_auto_units_fractional_seconds_and_negative_epochs() {
    for (input, unit, expected) in [
        ("0", "s", "1970-01-01T00:00:00.000Z"),
        ("-1", "ms", "1969-12-31T23:59:59.999Z"),
        ("-0.5", "s", "1969-12-31T23:59:59.500Z"),
        ("1718000000123", "auto", "2024-06-10T06:13:20.123Z"),
        ("1718000000.123", "", "2024-06-10T06:13:20.123Z"),
        ("1000", "ms", "1970-01-01T00:00:01.000Z"),
    ] {
        let result = time("timestamp-to-date", input, unit);
        assert!(result.contains(expected), "{result}");
        assert!(result.contains("本地时间") && result.contains("UTC") && result.contains("天前"));
    }
}

#[test]
fn explicit_zones_are_respected_and_seconds_use_floor() {
    let epoch = time("date-to-timestamp", "1970-01-01T08:00:00+08:00", "");
    assert!(epoch.contains("毫秒  0\n"));
    let before_epoch = time("date-to-timestamp", "1969-12-31T23:59:59.999Z", "");
    assert!(before_epoch.starts_with("秒  -1\n毫秒  -1\n"));
    assert!(time("date-to-timestamp", "2024-02-29 11:22:33", "").contains("2024-02-29 11:22:33"));
    assert!(time("date-to-timestamp", "2024-02-29", "").contains("2024-02-29 00:00:00"));
}

#[test]
fn malformed_and_out_of_range_dates_are_errors() {
    for invalid in [
        "2023-02-29",
        "2024-02-30 01:02:03",
        "2024-01-01 24:00:00",
        "不是日期",
    ] {
        assert!(run("date-to-timestamp", invalid, "", None)
            .unwrap_err()
            .contains("日期"));
    }
    for (invalid, unit) in [
        ("NaN", "s"),
        ("1.2", "ms"),
        ("1", "minute"),
        ("1e9", "auto"),
        ("9999999999999999999", "s"),
    ] {
        assert!(run("timestamp-to-date", invalid, unit, None)
            .unwrap_err()
            .contains("时间戳"));
    }
}

#[test]
fn cron_skips_weekends_excludes_start_and_preserves_offset() {
    let result = time("cron", "0 9 * * 1-5", "2024-03-01T09:00:00+08:00");
    assert!(result.contains("周一至周五") && result.contains("09:00"));
    assert_eq!(
        result.lines().filter(|line| line.starts_with('#')).count(),
        5
    );
    assert!(!result.contains("2024-03-02"));
    for day in 4..=8 {
        assert!(
            result.contains(&format!("2024-03-0{day} 09:00:00 +08:00")),
            "{result}"
        );
    }
}

#[test]
fn cron_seconds_steps_leap_days_and_sunday_are_real_occurrences() {
    let stepped = time("cron", "*/15 * * * * *", "2024-02-29T23:59:35Z");
    for expected in [
        "2024-02-29 23:59:45",
        "2024-03-01 00:00:00",
        "2024-03-01 00:00:45",
    ] {
        assert!(stepped.contains(expected), "{stepped}");
    }
    let leap = time("cron", "0 0 29 FEB *", "2024-02-29T00:00:00Z");
    assert!(
        leap.contains("2028-02-29") && leap.contains("2044-02-29"),
        "{leap}"
    );
    for sunday in ["0", "7", "SUN"] {
        let result = time("cron", &format!("0 0 * * {sunday}"), "2024-03-01T00:00:00Z");
        assert!(result.contains("2024-03-03 00:00:00"), "{result}");
    }
}

#[test]
fn preset_actions_supply_expressions_and_allow_edits() {
    for (action, expected) in [
        ("cron-minute", "2024-03-01 13:15:00"),
        ("cron-hour", "2024-03-01 14:00:00"),
        ("cron-midnight", "2024-03-02 00:00:00"),
        ("cron-weekdays", "2024-03-04 09:00:00"),
    ] {
        assert!(time(action, "", "2024-03-01 13:14:15").contains(expected));
    }
    assert!(time("cron-hour", "0 15 * * *", "2024-03-01 13:14:15").contains("2024-03-01 15:00:00"));
}

#[test]
fn invalid_or_unsatisfiable_cron_is_never_a_fabricated_schedule() {
    for bad in [
        "",
        "* * * *",
        "* * * * * * *",
        "60 * * * *",
        "*/0 0 * * *",
        "1,,2 * * * *",
        "0 0 31 2 *",
        "0 0 * * 8",
    ] {
        assert!(
            run("cron", bad, "", None).unwrap_err().contains("Cron"),
            "{bad}"
        );
    }
}
