// STAR*NET V10 manual, chapter 4, has this radius and coefficient as its defaults
const EARTH_RADIUS_METRES: f64 = 6_372_000.0;
// bomford's coefficient is the refraction angle over the angle between the ends at the earth's centre
const REFRACTION_COEFFICIENT: f64 = 0.07;

pub(super) struct ReducedSight {
    pub horizontal_metres: f64,
    pub rise_metres: f64,
}

pub(super) fn reduced_sight(slope_metres: f64, zenith_radians: f64) -> ReducedSight {
    let central_angle = slope_metres * zenith_radians.sin() / EARTH_RADIUS_METRES;
    let (sine, cosine) = (zenith_radians + REFRACTION_COEFFICIENT * central_angle).sin_cos();
    let along = slope_metres * sine;
    let up = EARTH_RADIUS_METRES + slope_metres * cosine;
    let rise_metres = along.hypot(up) - EARTH_RADIUS_METRES;
    ReducedSight {
        horizontal_metres: along.atan2(up) * (EARTH_RADIUS_METRES + rise_metres / 2.0),
        rise_metres,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_sight_rises_by_curvature_less_refraction() {
        // https://my.civil.utah.edu/~bartlett/CVEEN%202410/lecture%20sp%202022/L4%20%20L5-%20Leveling.pdf has 0.0675 K squared metres over K kilometres
        for kilometres in [0.1, 1.0, 5.0] {
            let reduced = reduced_sight(kilometres * 1000.0, std::f64::consts::FRAC_PI_2);
            let expected = 0.0675 * kilometres * kilometres;
            assert!(
                (reduced.rise_metres - expected).abs() < 0.0001 * kilometres * kilometres,
                "{}",
                reduced.rise_metres
            );
        }
    }

    #[test]
    fn a_steep_sight_has_the_horizontal_distance_of_its_mean_height() {
        // the first order expansion, S sin z - (1 - 2k) S^2 sin z cos z / 2R
        let zenith = 80.0_f64.to_radians();
        let slope = 300.0;
        let first_order = slope * zenith.sin()
            - 0.86 * slope * slope * zenith.sin() * zenith.cos() / (2.0 * 6_372_000.0);
        let reduced = reduced_sight(slope, zenith);
        assert!((reduced.horizontal_metres - first_order).abs() < 1e-6);
        let plane_rise = slope * zenith.cos();
        let correction = 0.86 * (slope * zenith.sin()).powi(2) / (2.0 * 6_372_000.0);
        assert!((reduced.rise_metres - plane_rise - correction).abs() < 1e-6);
    }
}
