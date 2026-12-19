//! How long, as typed on the command line: "30m", "2h", "1d", or several together as in "1h 30m".

use std::time::Duration;

/// What is typed after `--expires` and `--time`. Whole numbers, each with its unit, added up.
pub fn parse(text: &str) -> Result<Duration, String> {
    const HOW: &str = "write it as 30m, 2h, 1d or 1h30m";
    let mut secs: u64 = 0;
    let mut rest = text.trim();
    if rest.is_empty() {
        return Err(HOW.into());
    }
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit()).ok_or(HOW)?;
        let (number, after) = rest.split_at(digits);
        let number: u64 = number.parse().map_err(|_| HOW)?;
        let after = after.trim_start();
        let end = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        let (unit, after) = after.split_at(end);
        let unit = match unit {
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
            "d" | "day" | "days" => 86_400,
            "w" | "wk" | "wks" | "week" | "weeks" => 7 * 86_400,
            "M" | "month" | "months" => {
                return Err("months are not read; write days, such as 30d".into());
            }
            _ => return Err(HOW.into()),
        };
        secs = number
            .checked_mul(unit)
            .and_then(|s| secs.checked_add(s))
            .ok_or("that is too long")?;
        rest = after.trim_start();
    }
    Ok(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ways_a_duration_is_typed() {
        for (text, secs) in [
            ("45s", 45),
            ("30m", 1800),
            ("2h", 7200),
            ("1d", 86_400),
            ("2 days", 172_800),
            ("1week", 604_800),
            ("1h30m", 5400),
            (" 1h 30min ", 5400),
            ("0s", 0),
        ] {
            assert_eq!(parse(text), Ok(Duration::from_secs(secs)), "{text}");
        }
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        // "1M" was a month to the crate used before: never a minute, so it is refused, not guessed.
        for text in [
            "",
            " ",
            "30",
            "m",
            "1h30",
            "-1h",
            "1.5h",
            "1M",
            "1 fortnight",
            "1h,2m",
            "٣h",
            "99999999999999999999s",
            "18446744073709551615w",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
        assert!(parse("1M").unwrap_err().contains("write days"));
    }
}
