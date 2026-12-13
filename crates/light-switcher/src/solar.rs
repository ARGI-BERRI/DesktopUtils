use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

#[derive(Debug, Clone, Copy)]
pub struct LocalClock {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub minute_of_day: u16,
    pub utc_offset_min: i32,
}

pub fn current_local_clock() -> LocalClock {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut tzi: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    let tz_state = unsafe {
        GetLocalTime(&mut st);
        GetTimeZoneInformation(&mut tzi)
    };

    // Windows TIME_ZONE_INFORMATION.Bias satisfies: UTC = local + Bias.
    // Therefore local_utc_offset = -(Bias + active_bias).
    let extra_bias = match tz_state {
        2 => tzi.DaylightBias, // TIME_ZONE_ID_DAYLIGHT
        1 => tzi.StandardBias, // TIME_ZONE_ID_STANDARD
        _ => 0,
    };
    let utc_offset_min = -(tzi.Bias + extra_bias);

    LocalClock {
        year: st.wYear,
        month: st.wMonth,
        day: st.wDay,
        minute_of_day: st.wHour * 60 + st.wMinute,
        utc_offset_min,
    }
}

fn is_leap_year(year: u16) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn day_of_year(year: u16, month: u16, day: u16) -> u16 {
    const CUMULATIVE: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let idx = month.clamp(1, 12) as usize - 1;
    let mut doy = CUMULATIVE[idx] + day;
    if month > 2 && is_leap_year(year) {
        doy += 1;
    }
    doy
}

/// Computes local `(sunrise_min, sunset_min)` in minutes from midnight `[0..1440)`
/// using the NOAA solar position equations.
pub fn compute_sunrise_sunset(
    year: u16,
    month: u16,
    day: u16,
    latitude: f64,
    longitude: f64,
    utc_offset_min: i32,
) -> Option<(u16, u16)> {
    let doy = day_of_year(year, month, day) as f64;
    let days_in_year = if is_leap_year(year) { 366.0 } else { 365.0 };
    let gamma = (2.0 * std::f64::consts::PI / days_in_year) * (doy - 1.0);

    let eqtime = 229.18
        * (0.000075
            + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());

    let decl = 0.006918
        - 0.399912 * gamma.cos()
        + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();

    let lat_rad = latitude.to_radians();
    let zenith_rad = 90.833_f64.to_radians();
    let cos_ha =
        zenith_rad.cos() / (lat_rad.cos() * decl.cos()) - lat_rad.tan() * decl.tan();

    if !(-1.0..=1.0).contains(&cos_ha) {
        return None;
    }

    let ha_deg = cos_ha.acos().to_degrees();
    let offset = utc_offset_min as f64;
    let sunrise = (720.0 - 4.0 * (longitude + ha_deg) - eqtime + offset)
        .round()
        .clamp(0.0, 1439.0) as u16;
    let sunset = (720.0 - 4.0 * (longitude - ha_deg) - eqtime + offset)
        .round()
        .clamp(0.0, 1439.0) as u16;

    Some((sunrise, sunset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokyo_sunrise_sunset_reasonable() {
        // Tokyo: 35.6762 N, 139.6503 E, UTC+9 (540 min)
        let (sr_eq, ss_eq) = compute_sunrise_sunset(2026, 3, 20, 35.6762, 139.6503, 540).unwrap();
        // ~05:45 (345) and ~17:53 (1073)
        assert!((335..=360).contains(&sr_eq), "equinox sunrise={sr_eq}");
        assert!((1060..=1085).contains(&ss_eq), "equinox sunset={ss_eq}");

        let (sr_sum, ss_sum) = compute_sunrise_sunset(2026, 6, 21, 35.6762, 139.6503, 540).unwrap();
        // ~04:25 (265) and ~19:00 (1140)
        assert!((255..=280).contains(&sr_sum), "summer sunrise={sr_sum}");
        assert!((1125..=1155).contains(&ss_sum), "summer sunset={ss_sum}");

        let (sr_win, ss_win) =
            compute_sunrise_sunset(2026, 12, 21, 35.6762, 139.6503, 540).unwrap();
        // ~06:47 (407) and ~16:32 (992)
        assert!((395..=420).contains(&sr_win), "winter sunrise={sr_win}");
        assert!((980..=1005).contains(&ss_win), "winter sunset={ss_win}");
    }

    #[test]
    fn polar_region_returns_none_during_midnight_sun() {
        assert!(compute_sunrise_sunset(2026, 6, 21, 78.22, 15.65, 120).is_none());
    }
}
