use std::f64::consts::PI;

use crate::Direction;

pub(super) const CONFIDENCE: f64 = 0.95;
// Baarda's test at the 0.1% level, two-sided
pub(super) const LARGEST_STANDARDIZED_RESIDUAL: f64 = 3.29;

fn natural_logarithm_of_gamma_of_half(twice: usize) -> f64 {
    let (mut argument, mut logarithm) = if twice.is_multiple_of(2) {
        (1.0, 0.0)
    } else {
        (0.5, 0.5 * PI.ln())
    };
    let end = twice as f64 / 2.0;
    while argument < end {
        logarithm += argument.ln();
        argument += 1.0;
    }
    logarithm
}

struct IncompleteGamma {
    shape: f64,
    logarithm_of_gamma: f64,
}

const LARGEST_RELATIVE_TERM: f64 = 1e-15;

impl IncompleteGamma {
    fn lower_fraction(&self, x: f64) -> f64 {
        if x == 0.0 {
            return 0.0;
        }
        let front = (self.shape * x.ln() - x - self.logarithm_of_gamma).exp();
        // the series and the continued fraction of DLMF 8.11.4 and 8.9.2, each fast on its side of shape + 1
        if x < self.shape + 1.0 {
            let mut denominator = self.shape;
            let mut term = 1.0 / self.shape;
            let mut sum = term;
            while term > sum * LARGEST_RELATIVE_TERM {
                denominator += 1.0;
                term *= x / denominator;
                sum += term;
            }
            return front * sum;
        }
        let mut b = x + 1.0 - self.shape;
        let mut c = f64::INFINITY;
        let mut d = 1.0 / b;
        let mut fraction = d;
        let mut step = 0.0;
        loop {
            step += 1.0;
            let a = -step * (step - self.shape);
            b += 2.0;
            d = 1.0 / (a * d + b);
            c = b + a / c;
            let change = c * d;
            fraction *= change;
            if (change - 1.0).abs() < LARGEST_RELATIVE_TERM {
                return 1.0 - front * fraction;
            }
        }
    }
}

pub fn chi_squared_quantile(probability: f64, degrees_of_freedom: usize) -> f64 {
    let distribution = IncompleteGamma {
        shape: degrees_of_freedom as f64 / 2.0,
        logarithm_of_gamma: natural_logarithm_of_gamma_of_half(degrees_of_freedom),
    };
    let is_below = |chi_squared: f64| distribution.lower_fraction(chi_squared / 2.0) < probability;
    let mut low = 0.0;
    let mut high = degrees_of_freedom as f64;
    while is_below(high) {
        low = high;
        high *= 2.0;
    }
    loop {
        let middle = (low + high) / 2.0;
        if middle <= low || middle >= high {
            return middle;
        }
        if is_below(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalTestResult {
    Passed,
    AboveUpperBound,
    BelowLowerBound,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobalTest {
    pub sigma_zero: f64,
    pub lower_bound: f64,
    pub upper_bound: f64,
}

impl GlobalTest {
    pub(super) fn new(sum_of_squares: f64, degrees_of_freedom: usize) -> Self {
        let sigma = |chi_squared: f64| (chi_squared / degrees_of_freedom as f64).sqrt();
        let tail = (1.0 - CONFIDENCE) / 2.0;
        Self {
            sigma_zero: sigma(sum_of_squares),
            lower_bound: sigma(chi_squared_quantile(tail, degrees_of_freedom)),
            upper_bound: sigma(chi_squared_quantile(1.0 - tail, degrees_of_freedom)),
        }
    }

    pub fn result(&self) -> GlobalTestResult {
        if self.sigma_zero > self.upper_bound {
            GlobalTestResult::AboveUpperBound
        } else if self.sigma_zero < self.lower_bound {
            GlobalTestResult::BelowLowerBound
        } else {
            GlobalTestResult::Passed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PositionCovariance {
    pub easting_variance: f64,
    pub northing_variance: f64,
    pub covariance: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ErrorEllipse {
    pub semi_major: f64,
    pub semi_minor: f64,
    pub major_azimuth: Direction,
}

impl ErrorEllipse {
    pub(super) fn new(covariance: PositionCovariance) -> Self {
        let PositionCovariance {
            easting_variance,
            northing_variance,
            covariance,
        } = covariance;
        let mean = (easting_variance + northing_variance) / 2.0;
        let half_difference = (northing_variance - easting_variance) / 2.0;
        let largest = mean + half_difference.hypot(covariance);
        // the smallest eigenvalue from the determinant, since the difference of two near equal numbers rounds below zero
        let determinant = easting_variance * northing_variance - covariance * covariance;
        let smallest = if determinant > 0.0 {
            determinant / largest
        } else {
            0.0
        };
        let azimuth = 0.5 * covariance.atan2(half_difference);
        Self {
            semi_major: largest.sqrt(),
            semi_minor: smallest.sqrt(),
            major_azimuth: Direction::from_azimuth_radians(azimuth.rem_euclid(PI)),
        }
    }

    pub(super) fn scaled(self, factor: f64) -> Self {
        Self {
            semi_major: self.semi_major * factor,
            semi_minor: self.semi_minor * factor,
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum VarianceFactor {
    Known,
    Estimated { degrees_of_freedom: usize },
}

impl VarianceFactor {
    pub fn ellipse_confidence_multiplier(self) -> f64 {
        let outside = 1.0 - CONFIDENCE;
        match self {
            Self::Known => (-2.0 * outside.ln()).sqrt(),
            Self::Estimated { degrees_of_freedom } => {
                // the F quantile at p with 2 and n degrees of freedom is n/2 ((1 - p)^(-2/n) - 1), and the multiplier is the root of twice it
                let degrees = degrees_of_freedom as f64;
                (degrees * (outside.powf(-2.0 / degrees) - 1.0)).sqrt()
            }
        }
    }
}
