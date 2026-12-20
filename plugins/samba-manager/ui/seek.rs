pub(super) fn parse_seek_input(raw: &str) -> Option<f64> {
    let parts = raw.trim().split(':').collect::<Vec<_>>();
    if parts.len() > 3 {
        return None;
    }
    let mut value = 0.;
    for (i, part) in parts.iter().enumerate() {
        let n = part.trim().parse::<f64>().ok()?;
        if !n.is_finite()
            || n < 0.
            || (i > 0 && n >= 60.)
            || (i + 1 < parts.len() && n.fract() != 0.)
        {
            return None;
        }
        value = value * 60. + n;
    }
    value.is_finite().then_some(value)
}

pub(super) fn position(x: f32, left: f32, width: f32, duration: f64) -> Option<f64> {
    if width <= 0. || duration <= 0. || !duration.is_finite() {
        return None;
    }
    let ratio = (x - left) / width;
    ratio
        .is_finite()
        .then(|| f64::from(ratio.clamp(0., 1.)) * duration)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn position_tracks_bounds_and_duration() {
        assert_eq!(position(50., 20., 120., 180.), Some(45.));
        assert_eq!(position(-1., 20., 120., 180.), Some(0.));
        assert_eq!(position(500., 20., 120., 180.), Some(180.));
        assert_eq!(position(500., 20., 0., 180.), None);
        assert_eq!(position(500., 20., 120., 0.), None);
    }
    #[test]
    fn parse_timestamp_rejects_invalid_parts() {
        assert_eq!(parse_seek_input("01:02:03.5"), Some(3723.5));
        assert_eq!(parse_seek_input("90:01"), Some(5401.));
        assert_eq!(parse_seek_input("91.5"), Some(91.5));
        for raw in ["", "-1", "NaN", "inf", "1:60", "3:xx", "1:2:3:4"] {
            assert_eq!(parse_seek_input(raw), None);
        }
    }
}
