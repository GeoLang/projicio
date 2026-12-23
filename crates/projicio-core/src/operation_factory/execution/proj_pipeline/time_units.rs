// adapted from PROJ src/conversions/unitconvert.cpp and src/param.cpp (pj_parse_t_final) (MIT), see LICENSES/PROJ-MIT.txt

use crate::Error;

// unitconvert.cpp's time_units, which convert through the modified Julian date
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TimeUnit {
    ModifiedJulianDate,
    DecimalYear,
    GpsWeek,
    YearMonthDay,
}

// unitconvert.cpp's modified Julian date of 1980-01-06, where GPS weeks start
const GPS_WEEK_EPOCH: f64 = 44244.0;
const DAYS_IN_MONTH: [u64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_year(year: i64) -> i64 {
    if is_leap_year(year) { 366 } else { 365 }
}

fn days_in_month(year: i64, month: u64) -> u64 {
    let month = month.clamp(1, 12);
    let days = DAYS_IN_MONTH[(month - 1) as usize];
    if is_leap_year(year) && month == 2 {
        days + 1
    } else {
        days
    }
}

fn day_number_in_year(year: i64, month: u64, day: u64) -> u64 {
    let month = month.clamp(1, 12);
    let day = day.min(days_in_month(year, month));
    (1..month)
        .map(|earlier| days_in_month(year, earlier))
        .sum::<u64>()
        + day
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(super) fn decimal_year_now() -> Result<f64, String> {
    // param.cpp pj_parse_t_final divides localtime_r's zero-based day of the year by the days in the year
    let now = jiff::ZonedDateTime::now();
    Ok(f64::from(now.year()) + f64::from(now.day_of_year() - 1) / f64::from(now.days_in_year()))
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(super) fn decimal_year_now() -> Result<f64, String> {
    // std's SystemTime::now panics on wasm32-unknown-unknown
    Err("+t_final=now reads the clock, which wasm32-unknown-unknown does not have".to_string())
}

fn decimal_year_to_modified_julian_date(decimal_year: f64) -> f64 {
    // unitconvert.cpp answers 0 outside these years, NaN included
    if !(-10000.0..=10000.0).contains(&decimal_year) {
        return 0.0;
    }
    let year = decimal_year.floor() as i64;
    let fractional_year = decimal_year - year as f64;
    let leap_days = (1859..year)
        .filter(|earlier| is_leap_year(*earlier))
        .count();
    ((year - 1859) * 365 + 14 + 31) as f64
        + fractional_year * days_in_year(year) as f64
        + leap_days as f64
}

const DAYS_IN_400_GREGORIAN_YEARS: f64 = 146_097.0;

fn modified_julian_date_to_decimal_year(modified_julian_date: f64) -> Result<f64, Error> {
    let past_year_count = || {
        Error::ProjectionError(format!(
            "unitconvert: modified Julian date {modified_julian_date} is past year 2147483647, where PROJ's year count wraps"
        ))
    };
    let mut year_start = 14.0 + 31.0;
    let skipped_cycles = ((modified_julian_date - year_start) / DAYS_IN_400_GREGORIAN_YEARS)
        .floor()
        .max(0.0);
    // unitconvert.cpp mjd_to_decimalyear counts years in an int, which wraps to negative years past 2147483647, and never returns for an infinite date
    if 1859.0 + 400.0 * skipped_cycles > f64::from(i32::MAX) {
        return Err(past_year_count());
    }
    year_start += skipped_cycles * DAYS_IN_400_GREGORIAN_YEARS;
    let mut year = 1859 + 400 * skipped_cycles as i64;
    while modified_julian_date >= year_start {
        year_start += days_in_year(year) as f64;
        year += 1;
    }
    year -= 1;
    if year > i64::from(i32::MAX) {
        return Err(past_year_count());
    }
    year_start -= days_in_year(year) as f64;
    Ok(year as f64 + (modified_julian_date - year_start) / days_in_year(year) as f64)
}

fn leap_days_before(year: i64) -> i64 {
    let years = year - 1;
    years.div_euclid(4) - years.div_euclid(100) + years.div_euclid(400)
}

fn year_month_day_to_modified_julian_date(date: f64) -> Result<f64, Error> {
    // f64 skips whole numbers past 2 to the 53, so such dates have no day
    if date.abs() > 2_f64.powi(f64::MANTISSA_DIGITS as i32) {
        return Err(Error::ProjectionError(format!(
            "unitconvert: {date} is too large for a YYYYMMDD date"
        )));
    }
    let year = (date / 10000.0).floor() as i64;
    let month = ((date - (year * 10000) as f64) / 100.0).floor() as i64;
    let day = (date - (year * 10000) as f64 - (month * 100) as f64).floor() as i64;
    // unitconvert.cpp passes the month and day as unsigned, so a negative month reads as December and a negative day as the month's last
    let days_before_year = if year > 1859 {
        (year - 1859) * 365 + leap_days_before(year) - leap_days_before(1859)
    } else {
        0
    };
    Ok(day_number_in_year(year, month as u64, day as u64) as f64
        + days_before_year as f64
        + 13.0
        + 31.0)
}

fn modified_julian_date_to_year_month_day(modified_julian_date: f64) -> Result<f64, Error> {
    let rounded = modified_julian_date.round();
    // unitconvert.cpp casts the rounded date to an unsigned int, which wraps a negative date
    if !(0.0..=f64::from(i32::MAX)).contains(&rounded) {
        return Err(Error::ProjectionError(format!(
            "unitconvert: modified Julian date {modified_julian_date} has no YYYYMMDD date"
        )));
    }
    let date = rounded as u64;
    let mut year_start: u64 = 14 + 31;
    let mut year: i64 = 1859;
    while date >= year_start {
        year_start += days_in_year(year) as u64;
        year += 1;
    }
    year -= 1;
    year_start -= days_in_year(year) as u64;
    let mut month: u64 = 1;
    while year_start + days_in_month(year, month) <= date {
        year_start += days_in_month(year, month);
        month += 1;
    }
    let day = date - year_start + 1;
    Ok(year as f64 * 10000.0 + month as f64 * 100.0 + day as f64)
}

impl TimeUnit {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "mjd" => Some(Self::ModifiedJulianDate),
            "decimalyear" => Some(Self::DecimalYear),
            "gps_week" => Some(Self::GpsWeek),
            "yyyymmdd" => Some(Self::YearMonthDay),
            _ => None,
        }
    }

    fn modified_julian_date_of(self, time: f64) -> Result<f64, Error> {
        match self {
            Self::ModifiedJulianDate => Ok(time),
            Self::DecimalYear => Ok(decimal_year_to_modified_julian_date(time)),
            Self::GpsWeek => Ok(GPS_WEEK_EPOCH + time * 7.0),
            Self::YearMonthDay => year_month_day_to_modified_julian_date(time),
        }
    }

    fn time_at_modified_julian_date(self, modified_julian_date: f64) -> Result<f64, Error> {
        match self {
            Self::ModifiedJulianDate => Ok(modified_julian_date),
            Self::DecimalYear => modified_julian_date_to_decimal_year(modified_julian_date),
            Self::GpsWeek => Ok((modified_julian_date - GPS_WEEK_EPOCH) / 7.0),
            Self::YearMonthDay => modified_julian_date_to_year_month_day(modified_julian_date),
        }
    }
}

// unitconvert.cpp's t_in and t_out
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TimeConversion {
    pub(super) input: Option<TimeUnit>,
    pub(super) output: Option<TimeUnit>,
}

impl TimeConversion {
    pub(super) fn forward(&self, time: f64) -> Result<f64, Error> {
        // unitconvert.cpp forward_4d
        let time = match self.input {
            Some(unit) => unit.modified_julian_date_of(time)?,
            None => time,
        };
        match self.output {
            Some(unit) => unit.time_at_modified_julian_date(time),
            None => Ok(time),
        }
    }

    pub(super) fn inverse(&self, time: f64) -> Result<f64, Error> {
        // unitconvert.cpp reverse_4d
        let time = match self.output {
            Some(unit) => unit.modified_julian_date_of(time)?,
            None => time,
        };
        match self.input {
            Some(unit) => unit.time_at_modified_julian_date(time),
            None => Ok(time),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ProjPipeline;

    fn time_forward(definition: &str, time: f64) -> f64 {
        ProjPipeline::new(definition)
            .unwrap()
            .forward([0.0, 0.0, 0.0, time])
            .unwrap()[3]
    }

    fn time_inverse(definition: &str, time: f64) -> f64 {
        ProjPipeline::new(definition)
            .unwrap()
            .inverse([0.0, 0.0, 0.0, time])
            .unwrap()[3]
    }

    #[test]
    fn time_units_convert_both_ways() {
        // gie_self_tests.cpp unitconvert_selftest, which no gie file covers
        let cases = [
            ("decimalyear", "decimalyear", 2004.25, 2004.25),
            ("gps_week", "gps_week", 1782.0, 1782.0),
            ("mjd", "mjd", 57390.0, 57390.0),
            ("gps_week", "decimalyear", 1877.71428, 2016.0),
            ("yyyymmdd", "yyyymmdd", 20170131.0, 20170131.0),
        ];
        for (input, output, time, expected) in cases {
            let definition = format!("+proj=unitconvert +t_in={input} +t_out={output}");
            let converted = time_forward(&definition, time);
            assert!(
                (converted - expected).abs() < 1e-6,
                "{definition}: {converted}"
            );
            let back = time_inverse(&definition, converted);
            assert!((back - time).abs() < 1e-6, "{definition}: {back}");
        }
    }

    #[test]
    fn decimal_years_convert_to_dates_and_back() {
        // gie_self_tests.cpp unitconvert_selftest_date
        let to_date = "+proj=unitconvert +t_in=decimalyear +t_out=yyyymmdd";
        for (time, expected) in [
            (2022.0027, 20220102.0),
            (1990.0, 19900101.0),
            (2004.1612, 20040229.0),
            (1899.999, 19000101.0),
        ] {
            let converted = time_forward(to_date, time);
            assert!((converted - expected).abs() < 1e-6, "{time}: {converted}");
        }
        let to_decimal_year = "+proj=unitconvert +t_in=yyyymmdd +t_out=decimalyear";
        for (time, expected) in [
            (20220102.0, 2022.0027397),
            (19900101.0, 1990.0),
            (20040229.0, 2004.1612022),
            (18991231.0, 1899.9972603),
        ] {
            let converted = time_forward(to_decimal_year, time);
            assert!((converted - expected).abs() < 1e-6, "{time}: {converted}");
        }
    }

    #[test]
    fn unitconvert_refuses_dates_proj_wraps_or_never_converts() {
        // proj990.sh cct -d 4 +proj=unitconvert +t_in=mjd +t_out=decimalyear prints 2739765.8822 at 0 0 0 1e9 and the wrapped year -2104639831.5328 at 0 0 0 8e11, and never returns at 0 0 0 inf
        let to_decimal_year = "+proj=unitconvert +t_in=mjd +t_out=decimalyear";
        assert!((time_forward(to_decimal_year, 1e9) - 2_739_765.882_2).abs() < 1e-4);
        let pipeline = ProjPipeline::new(to_decimal_year).unwrap();
        for time in [8e11, 1e300, f64::INFINITY] {
            assert!(pipeline.forward([0.0, 0.0, 0.0, time]).is_err(), "{time}");
        }
        // proj990.sh cct -d 4 +proj=unitconvert +t_in=mjd +t_out=yyyymmdd prints the wrapped date 117610781207 at 0 0 0 -365, and never returns at 0 0 0 -1
        let pipeline = ProjPipeline::new("+proj=unitconvert +t_in=mjd +t_out=yyyymmdd").unwrap();
        for time in [-365.0, -1.0, f64::INFINITY] {
            assert!(pipeline.forward([0.0, 0.0, 0.0, time]).is_err(), "{time}");
        }
    }

    #[test]
    fn dates_far_in_the_future_convert_at_once() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let to_modified_julian_date = "+proj=unitconvert +t_in=yyyymmdd +t_out=mjd";
            for cycles in [1.0, 249_999_995.0] {
                let date = (2000.0 + 400.0 * cycles) * 10_000.0 + 101.0;
                sender
                    .send((cycles, time_forward(to_modified_julian_date, date)))
                    .unwrap();
            }
        });
        let ten_seconds = std::time::Duration::from_secs(10);
        for expected_cycles in [1.0, 249_999_995.0] {
            let (cycles, converted) = receiver.recv_timeout(ten_seconds).unwrap();
            // 400 Gregorian years are 146097 days, and 20000101 is modified Julian date 51544
            assert_eq!(cycles, expected_cycles);
            assert_eq!(converted, 51_544.0 + 146_097.0 * cycles);
        }
    }

    #[test]
    fn dates_without_a_day_are_refused() {
        let pipeline = ProjPipeline::new("+proj=unitconvert +t_in=yyyymmdd +t_out=mjd").unwrap();
        for time in [1e300, -1e300, f64::INFINITY] {
            assert!(pipeline.forward([0.0, 0.0, 0.0, time]).is_err(), "{time}");
        }
    }

    #[test]
    fn unknown_time_unit_is_refused() {
        assert!(ProjPipeline::new("+proj=unitconvert +t_in=fortnight").is_err());
    }

    #[test]
    fn decimal_year_now_reads_the_date_in_local_time() {
        const UTC_OFFSET_HOURS_VARIABLE: &str = "PROJICIO_TEST_UTC_OFFSET_HOURS";
        let Ok(offset_hours) = std::env::var(UTC_OFFSET_HOURS_VARIABLE) else {
            let test_name = format!(
                "{}::decimal_year_now_reads_the_date_in_local_time",
                module_path!().split_once("::").unwrap().1
            );
            // posix TZ rules count hours west of UTC, so <+14>-14 is UTC+14
            // at every instant UTC+14 or UTC-12 is on another date than UTC
            for (time_zone, offset_hours) in [("<+14>-14", 14), ("<-12>12", -12)] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([test_name.as_str(), "--exact"])
                    .env("TZ", time_zone)
                    .env(UTC_OFFSET_HOURS_VARIABLE, offset_hours.to_string())
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("1 passed"),
                    "TZ={time_zone}: {stdout}"
                );
            }
            return;
        };
        let offset_seconds = offset_hours.parse::<i64>().unwrap() * 3600;
        let local_modified_julian_date = || {
            let unix_seconds = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
            // 1970-01-01 is modified Julian date 40587
            40587 + (unix_seconds + offset_seconds).div_euclid(86_400)
        };
        let before = local_modified_julian_date();
        let decimal_year = super::decimal_year_now().unwrap();
        let after = local_modified_julian_date();
        let modified_julian_date = super::TimeUnit::DecimalYear
            .modified_julian_date_of(decimal_year)
            .unwrap()
            .round() as i64;
        assert!(
            (before..=after).contains(&modified_julian_date),
            "{decimal_year} is modified Julian date {modified_julian_date}, local dates from the clock are {before} to {after}"
        );
    }
}
