use crate::{example, Output};
use chrono::{
    DateTime, Datelike, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Timelike, Utc,
};
use croner::Cron;
use std::fmt::Display;

const DATE_ERROR: &str = "日期无效，请使用 YYYY-MM-DD HH:mm:ss 或带时区的 ISO 8601 日期时间";
const TS_ERROR: &str = "时间戳无效，请输入秒数（最多三位小数）或整数毫秒数";

fn local_date(text: &str) -> Result<DateTime<Local>, String> {
    if text.is_empty() {
        return Ok(Local::now());
    }
    let local = [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
    ]
    .iter()
    .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
    .or_else(|| {
        NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)
    })
    .ok_or(DATE_ERROR)?;
    Local
        .from_local_datetime(&local)
        .single()
        .ok_or_else(|| "本地日期时间不存在或有歧义，请使用带时区的 ISO 8601 格式".into())
}

fn timestamp(input: &str, unit: &str) -> Result<DateTime<Utc>, String> {
    let value = input.trim();
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (whole, fraction) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(a, b)| (a, Some(b)));
    let milliseconds = match unit.trim().to_ascii_lowercase().as_str() {
        "s" => false,
        "ms" => true,
        "" | "auto" => whole.len() >= 13,
        _ => return Err("时间戳单位应为 s、ms 或 auto".into()),
    };
    if value.is_empty() {
        return Ok(Utc::now());
    }
    if !whole.bytes().all(|c| c.is_ascii_digit()) {
        return Err(TS_ERROR.into());
    }
    let n = whole.parse::<i64>().map_err(|_| TS_ERROR)?;
    let part = match fraction {
        None => 0,
        Some(s)
            if !milliseconds
                && (1..=3).contains(&s.len())
                && s.bytes().all(|c| c.is_ascii_digit()) =>
        {
            s.parse::<i64>().map_err(|_| TS_ERROR)? * 10_i64.pow(3 - s.len() as u32)
        }
        _ => return Err(TS_ERROR.into()),
    };
    let ms = if milliseconds {
        n
    } else {
        n.checked_mul(1000)
            .and_then(|v| v.checked_add(part))
            .ok_or(TS_ERROR)?
    };
    let signed = if value.starts_with('-') { -ms } else { ms };
    DateTime::from_timestamp_millis(signed).ok_or_else(|| "时间戳超出支持范围".into())
}

fn relative(date: DateTime<Utc>) -> String {
    let seconds = (date - Utc::now()).num_seconds();
    let difference = seconds.unsigned_abs();
    let (unit, size) = match difference {
        0 => return "此刻".into(),
        1..=59 => ("秒", 1),
        60..=3599 => ("分钟", 60),
        3600..=86399 => ("小时", 3600),
        _ => ("天", 86400),
    };
    let period = (difference + size / 2) / size;
    let side = if seconds > 0 { "后" } else { "前" };
    format!("{period} {unit}{side}")
}

pub(crate) fn convert(action: &str, input: &str, extra: &str) -> Output {
    let utc = match action {
        "time-now" => Utc::now(),
        "timestamp-to-date" => timestamp(input, extra)?,
        "date-to-timestamp" => match DateTime::parse_from_rfc3339(input.trim()) {
            Ok(time) => time.to_utc(),
            Err(_) => local_date(input.trim())?.to_utc(),
        },
        _ => return Err("未知的时间操作".into()),
    };
    if !(1..=9999).contains(&utc.year()) || utc.nanosecond() >= 1_000_000_000 {
        return Err("日期或时间戳超出支持范围".into());
    }
    let local = utc.with_timezone(&Local);
    Ok(format!(
        "秒  {}\n毫秒  {}\n本地时间  {}\nUTC  {}\nISO 8601  {}\n相对时间  {}",
        utc.timestamp(),
        utc.timestamp_millis(),
        local.format("%Y-%m-%d %H:%M:%S%.3f %:z"),
        utc.format("%Y-%m-%d %H:%M:%S%.3f"),
        utc.to_rfc3339_opts(SecondsFormat::Millis, true),
        relative(utc)
    ))
}

fn describe([sec, min, hour, day, month, weekday]: [&str; 6]) -> String {
    let mut description = match (sec, min, hour) {
        ("*", "*", "*") => "每秒执行".to_string(),
        ("0", "*", "*") => "每分钟执行".to_string(),
        ("0", "0", "*") => "每小时整点执行".to_string(),
        (s, "*", "*") if s.starts_with("*/") => format!("每分钟从第 0 秒起，步长 {} 秒", &s[2..]),
        ("0", m, "*") if m.starts_with("*/") => format!("每小时从第 0 分起，步长 {} 分钟", &m[2..]),
        ("0", m, "*") => format!("每小时第 {m} 分钟执行"),
        (s, m, h) if [s, m, h].iter().all(|v| v.parse::<u8>().is_ok()) => {
            format!("{h:0>2}:{m:0>2}:{s:0>2} 执行")
        }
        _ => format!("按小时 {hour}、分钟 {min}、秒 {sec} 执行"),
    };
    if month != "*" {
        description.push_str(&format!("，月份 {month}"));
    }
    let by_day = !matches!(day, "*" | "?");
    if by_day {
        description.push_str(&format!("，每月 {day} 日"));
    }
    if !matches!(weekday, "*" | "?") {
        description.push_str(if by_day && !weekday.starts_with('+') {
            " 或 "
        } else {
            "，"
        });
        let weekday = weekday.trim_start_matches('+').to_ascii_uppercase();
        let name = match weekday.as_str() {
            "1-5" | "MON-FRI" => "周一至周五",
            "0" | "7" | "SUN" => "周日",
            "1" | "MON" => "周一",
            "2" | "TUE" => "周二",
            "3" | "WED" => "周三",
            "4" | "THU" => "周四",
            "5" | "FRI" => "周五",
            "6" | "SAT" => "周六",
            _ => &format!("星期 {weekday}"),
        };
        description.push_str(name);
    }
    description
}

fn schedule<Tz: TimeZone>(cron: Cron, start: DateTime<Tz>, mut result: String) -> Output
where
    Tz::Offset: Display,
{
    if !(1..croner::YEAR_UPPER_LIMIT).contains(&start.year()) || start.nanosecond() >= 1_000_000_000
    {
        return Err("Cron 起算日期超出范围".into());
    }
    let mut previous = start.with_nanosecond(0).ok_or(DATE_ERROR)?;
    result.push_str("\n未来 5 次执行时间");
    for i in 1..=5 {
        let next = cron
            .find_next_occurrence(&previous, false)
            .map_err(|_| "Cron 无法推算出五次执行时间，请检查月份、日期和起算时间")?;
        if next <= previous {
            return Err("Cron 遇到本地时区切换，请指定含时区偏移的起算时间".into());
        }
        result.push_str(&format!("\n#{i}  {}", next.format("%Y-%m-%d %H:%M:%S %:z")));
        previous = next;
    }
    Ok(result)
}

pub(crate) fn cron(action: &str, input: &str, extra: &str) -> Output {
    let expr = if action != "cron" && input.trim().is_empty() {
        example(action).0
    } else {
        input.trim()
    };
    if expr.len() > 256 {
        return Err("Cron 表达式不能超过 256 字节".into());
    }
    let mut fields: Vec<_> = expr.split_whitespace().collect();
    if fields.len() == 5 {
        fields.insert(0, "0");
    }
    let fields: [&str; 6] = fields
        .try_into()
        .map_err(|_| "Cron 应包含 5 或 6 个字段，按 [秒] 分 时 日 月 周 排列")?;
    if fields
        .iter()
        .any(|field| field.split(',').any(str::is_empty))
    {
        return Err("Cron 列表不能包含空值".into());
    }
    let cron = expr
        .parse::<Cron>()
        .map_err(|e| format!("Cron 表达式有误，请检查字段取值和步长。{e}"))?;
    let description = describe(fields);
    match DateTime::parse_from_rfc3339(extra.trim()) {
        Ok(time) => schedule(cron, time, description),
        Err(_) => schedule(cron, local_date(extra.trim())?, description),
    }
}
