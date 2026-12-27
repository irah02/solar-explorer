//! Where things really are on a given date.
//!
//! Time is counted in days since J2000 (2000-01-01 12:00 UTC). Planets move
//! on Kepler ellipses with their J2000 mean elements; that's within about a
//! degree for the planets and two for the Moon for decades either side of today, far
//! finer than the scene can show. (Distances are compressed for display, so
//! only the direction from the Sun is used.)

use std::f64::consts::TAU;

/// Days from 1970-01-01 00:00 to J2000.
const UNIX_TO_J2000: f64 = 10_957.5;

/// How a body moves around its parent. Angles in degrees.
pub struct Orbit {
    /// Sidereal period in Earth days.
    pub period: f64,
    /// Mean longitude at J2000.
    pub longitude: f64,
    /// Longitude of the point closest to the parent, at J2000.
    pub perihelion: f64,
    pub eccentricity: f64,
    /// How fast that point moves, in degrees per day (only the Moon's matters).
    pub precession: f64,
}

impl Orbit {
    pub const fn new(period: f64, longitude: f64, perihelion: f64, eccentricity: f64) -> Orbit {
        Orbit { period, longitude, perihelion, eccentricity, precession: 0. }
    }

    /// True ecliptic longitude, in radians from the March equinox, 0..TAU.
    pub fn angle(&self, days: f64) -> f64 {
        // Whole turns are dropped first: they carry no information and
        // would cost precision.
        let mean = (self.longitude.to_radians() + (days / self.period).fract() * TAU).rem_euclid(TAU);
        let m = mean - (self.perihelion + self.precession * days).to_radians();
        let e = self.eccentricity;
        // The equation of the centre: how far the body runs ahead of its mean.
        let ahead = (2. * e - e.powi(3) / 4.) * m.sin()
            + 1.25 * e * e * (2. * m).sin()
            + 13. / 12. * e.powi(3) * (3. * m).sin();
        (mean + ahead).rem_euclid(TAU)
    }
}

/// How far Earth has turned, in radians: the angle from the March equinox to
/// the Greenwich meridian (mean sidereal time).
pub fn earth_rotation(days: f64) -> f64 {
    // Split so that the whole turns don't cost precision.
    (280.460_618_37 + 360. * days.fract() + 0.985_647_366_29 * days).to_radians().rem_euclid(TAU)
}

/// The current time.
pub fn now() -> f64 {
    let unix =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64());
    unix / 86_400. - UNIX_TO_J2000
}

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Days since J2000 of a date at 00:00 UTC (proleptic Gregorian calendar).
fn from_civil(year: i64, month: i64, day: i64) -> f64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) as f64 - UNIX_TO_J2000
}

/// (year, month 1..=12, day, minutes since midnight), in UTC.
fn to_civil(days: f64) -> (i64, i64, i64, i64) {
    let minutes = ((days + UNIX_TO_J2000) * 1440. + 1e-4).floor() as i64;
    let z = minutes.div_euclid(1440) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day, minutes.rem_euclid(1440))
}

/// "14 Mar 2025"
pub fn date(days: f64) -> String {
    let (y, m, d, _) = to_civil(days);
    format!("{d} {} {y}", MONTHS[m as usize - 1])
}

/// "06:58 UTC"
pub fn time(days: f64) -> String {
    let minutes = to_civil(days).3;
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

/// "2025-03-14T06:58Z"
pub fn iso(days: f64) -> String {
    let (y, m, d, minutes) = to_civil(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}Z", minutes / 60, minutes % 60)
}

/// Reads "2025-03-14", "2025-03-14 06:58" or "2025-03-14T06:58Z" as UTC.
pub fn parse(text: &str) -> Result<f64, String> {
    let bad = || format!("`{text}` isn't a date: write it like 2025-03-14 or 2025-03-14 06:58");
    let clean = text.trim().trim_end_matches(['Z', 'z']);
    let (date, time) = clean.split_once(['T', 't', ' ']).unwrap_or((clean, "00:00"));
    let numbers =
        |s: &str, sep| s.trim().split(sep).map(|p| p.parse::<i64>().ok()).collect::<Option<Vec<_>>>();
    let (Some(date), Some(time)) = (numbers(date, '-'), numbers(time, ':')) else { return Err(bad()) };
    let ([y, m, d], [h, min, ..]) = (&date[..], &time[..]) else { return Err(bad()) };
    if !(1..=9999).contains(y) || !(1..=12).contains(m) || !(0..24).contains(h) || !(0..60).contains(min) {
        return Err(bad());
    }
    let days = from_civil(*y, *m, *d);
    // Rejects 30 February and the like: it would come back as another day.
    if *d < 1 || to_civil(days).2 != *d {
        return Err(bad());
    }
    Ok(days + (h * 60 + min) as f64 / 1440.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_convert_both_ways() {
        assert_eq!(parse("2000-01-01 12:00"), Ok(0.));
        for text in ["1969-07-20T20:17Z", "2000-02-29T00:00Z", "2024-12-31T23:59Z", "2026-12-27T06:05Z"] {
            assert_eq!(iso(parse(text).unwrap()), text);
        }
        let d = parse("2025-03-14 06:58").unwrap();
        assert_eq!((date(d).as_str(), time(d).as_str()), ("14 Mar 2025", "06:58 UTC"));
        for bad in [
            "",
            "soon",
            "2025-02-30",
            "2025-13-01",
            "2025-00-10",
            "2025-04-00",
            "2025-01-01 25:00",
            "14/03/2025",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn now_is_after_this_was_written() {
        assert!(now() > parse("2026-12-01").unwrap());
    }
}
