use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::{Error, WrittenValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DegreeOfCurve {
    HundredUnitArc(WrittenValue),
    HundredUnitChord(WrittenValue),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CurveElements {
    pub radius: Option<WrittenValue>,
    pub degree_of_curve: Option<DegreeOfCurve>,
    pub central_angle_radians: Option<WrittenValue>,
    pub arc_length: Option<WrittenValue>,
    pub chord_length: Option<WrittenValue>,
    pub tangent_length: Option<WrittenValue>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    radius: f64,
    central_angle_radians: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    Radius,
    ArcDegreeOfCurve,
    ChordDegreeOfCurve,
    CentralAngle,
    ArcLength,
    ChordLength,
    TangentLength,
}

#[derive(Clone, Copy)]
struct WrittenElement {
    element: Element,
    written: WrittenValue,
}

impl WrittenElement {
    fn moved_by_half_a_digit(self, sign: f64) -> Self {
        let value = self.written.value + sign * self.written.last_digit / 2.0;
        Self {
            element: self.element,
            written: WrittenValue {
                value,
                ..self.written
            },
        }
    }
}

impl Element {
    fn name(self) -> &'static str {
        match self {
            Self::Radius => "radius",
            Self::ArcDegreeOfCurve | Self::ChordDegreeOfCurve => "degree of curve",
            Self::CentralAngle => "central angle",
            Self::ArcLength => "arc",
            Self::ChordLength => "chord",
            Self::TangentLength => "tangent",
        }
    }

    fn fixes_radius(self) -> bool {
        matches!(
            self,
            Self::Radius | Self::ArcDegreeOfCurve | Self::ChordDegreeOfCurve
        )
    }

    fn is_angle(self) -> bool {
        matches!(
            self,
            Self::ArcDegreeOfCurve | Self::ChordDegreeOfCurve | Self::CentralAngle
        )
    }

    fn of(self, curve: &Curve) -> Option<f64> {
        match self {
            Self::Radius => Some(curve.radius),
            Self::ArcDegreeOfCurve => Some(100.0 / curve.radius),
            Self::ChordDegreeOfCurve => {
                (curve.radius >= 50.0).then(|| 2.0 * (50.0 / curve.radius).asin())
            }
            Self::CentralAngle => Some(curve.central_angle_radians),
            Self::ArcLength => Some(curve.arc_length()),
            Self::ChordLength => Some(curve.chord_length()),
            Self::TangentLength => curve.tangent_length(),
        }
    }
}

fn impossible(reason: impl Into<String>) -> Error {
    Error::ImpossibleCurve {
        reason: reason.into(),
    }
}

fn half_angle_with_ratio(ratio: impl Fn(f64) -> f64, wanted: f64, largest: f64) -> f64 {
    let is_rising = ratio(largest / 2.0) > ratio(largest / 4.0);
    let (mut low, mut high) = (0.0, largest);
    for _ in 0..64 {
        let middle = (low + high) / 2.0;
        if (ratio(middle) < wanted) == is_rising {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low + high) / 2.0
}

fn curve_from_radius(radius: f64, other: WrittenElement) -> Result<Curve, Error> {
    let value = other.written.value;
    let central_angle_radians = match other.element {
        Element::CentralAngle => value,
        Element::ArcLength => value / radius,
        Element::ChordLength if value > 2.0 * radius => {
            return Err(impossible(format!(
                "the chord {value} is longer than twice the radius {radius}"
            )));
        }
        Element::ChordLength => 2.0 * (value / (2.0 * radius)).asin(),
        Element::TangentLength => 2.0 * (value / radius).atan(),
        Element::Radius | Element::ArcDegreeOfCurve | Element::ChordDegreeOfCurve => {
            unreachable!("elements that fix the radius are never the second one")
        }
    };
    Curve::new(radius, central_angle_radians)
}

fn curve_from_two(first: WrittenElement, second: WrittenElement) -> Result<Curve, Error> {
    use Element::{ArcLength, CentralAngle, ChordLength, TangentLength};
    let (value, other) = (first.written.value, second.written.value);
    let half_angle = match (first.element, second.element) {
        (Element::Radius, _) => return curve_from_radius(value, second),
        (Element::ArcDegreeOfCurve, _) => return curve_from_radius(100.0 / value, second),
        (Element::ChordDegreeOfCurve, _) => {
            return curve_from_radius(50.0 / (value / 2.0).sin(), second);
        }
        (CentralAngle, _) => value / 2.0,
        (ArcLength, ChordLength) if other < value => {
            half_angle_with_ratio(|half| half.sin() / half, other / value, PI)
        }
        (ArcLength, ChordLength) => {
            return Err(impossible(format!(
                "the chord {other} is not shorter than the arc {value}"
            )));
        }
        (ArcLength, TangentLength) if 2.0 * other > value => {
            half_angle_with_ratio(|half| half.tan() / half, 2.0 * other / value, FRAC_PI_2)
        }
        (ArcLength, _) => {
            return Err(impossible(format!(
                "the tangent {other} is not longer than half the arc {value}"
            )));
        }
        (_, _) if value < 2.0 * other => (value / (2.0 * other)).acos(),
        _ => {
            return Err(impossible(format!(
                "the chord {value} is not shorter than twice the tangent {other}"
            )));
        }
    };
    let radius = match second.element {
        ArcLength => other / (2.0 * half_angle),
        ChordLength => other / (2.0 * half_angle.sin()),
        _ => other / half_angle.tan(),
    };
    Curve::new(radius, 2.0 * half_angle)
}

impl Curve {
    pub fn new(radius: f64, central_angle_radians: f64) -> Result<Self, Error> {
        if !(radius.is_finite() && radius > 0.0) {
            return Err(impossible(format!("the radius is {radius}")));
        }
        if !(central_angle_radians > 0.0 && central_angle_radians < TAU) {
            return Err(impossible(format!(
                "the central angle is {} degrees, and it must be between 0 and 360",
                central_angle_radians.to_degrees()
            )));
        }
        Ok(Self {
            radius,
            central_angle_radians,
        })
    }

    pub fn from_elements(elements: CurveElements) -> Result<Self, Error> {
        let degree_of_curve = elements.degree_of_curve.map(|degree| match degree {
            DegreeOfCurve::HundredUnitArc(angle) => (Element::ArcDegreeOfCurve, angle),
            DegreeOfCurve::HundredUnitChord(angle) => (Element::ChordDegreeOfCurve, angle),
        });
        let named = |element, value: Option<WrittenValue>| value.map(|value| (element, value));
        let given: Vec<WrittenElement> = [
            named(Element::Radius, elements.radius),
            degree_of_curve,
            named(Element::CentralAngle, elements.central_angle_radians),
            named(Element::ArcLength, elements.arc_length),
            named(Element::ChordLength, elements.chord_length),
            named(Element::TangentLength, elements.tangent_length),
        ]
        .into_iter()
        .flatten()
        .map(|(element, written)| WrittenElement { element, written })
        .collect();

        let Some((&first, others)) = given.split_first() else {
            return Err(Error::TooFewCurveElements { given: 0 });
        };
        let Some(&second) = others.iter().find(|other| !other.element.fixes_radius()) else {
            return Err(Error::TooFewCurveElements { given: 1 });
        };
        let curve = curve_from_two(first, second)?;
        let rounded_curves: Vec<Self> = [-1.0, 1.0]
            .into_iter()
            .flat_map(|sign| {
                [
                    curve_from_two(first.moved_by_half_a_digit(sign), second),
                    curve_from_two(first, second.moved_by_half_a_digit(sign)),
                ]
            })
            .flatten()
            .collect();
        for extra in others
            .iter()
            .filter(|other| other.element != second.element)
        {
            let written = extra.written.value;
            let computed = extra.element.of(&curve).ok_or_else(|| {
                impossible(format!(
                    "a curve with the other elements has no {}",
                    extra.element.name()
                ))
            })?;
            let rounding = rounded_curves
                .iter()
                .filter_map(|rounded| extra.element.of(rounded))
                .map(|rounded| (rounded - computed).abs())
                .fold(0.0, f64::max);
            // both defining elements can be off by half a digit at once
            if (written - computed).abs() > extra.written.last_digit + 2.0 * rounding {
                let shown = |value: f64| {
                    if extra.element.is_angle() {
                        value.to_degrees()
                    } else {
                        value
                    }
                };
                return Err(Error::ContradictoryCurveElement {
                    element: extra.element.name(),
                    written: shown(written),
                    computed: shown(computed),
                });
            }
        }
        Ok(curve)
    }

    pub(crate) fn scaled(&self, factor: f64) -> Self {
        Self {
            radius: self.radius * factor,
            ..*self
        }
    }

    pub(crate) fn with_chord_length(&self, chord_length: f64) -> Result<Self, Error> {
        if chord_length > 2.0 * self.radius {
            return Err(impossible(format!(
                "the adjusted chord {chord_length} is longer than twice the radius {}",
                self.radius
            )));
        }
        let smaller_angle = 2.0 * (chord_length / (2.0 * self.radius)).asin();
        let central_angle_radians = if self.central_angle_radians > PI {
            TAU - smaller_angle
        } else {
            smaller_angle
        };
        Self::new(self.radius, central_angle_radians)
    }

    pub fn radius(&self) -> f64 {
        self.radius
    }

    pub fn central_angle_radians(&self) -> f64 {
        self.central_angle_radians
    }

    pub fn arc_length(&self) -> f64 {
        self.radius * self.central_angle_radians
    }

    pub fn chord_length(&self) -> f64 {
        2.0 * self.radius * (self.central_angle_radians / 2.0).sin()
    }

    pub fn tangent_length(&self) -> Option<f64> {
        (self.central_angle_radians < PI)
            .then(|| self.radius * (self.central_angle_radians / 2.0).tan())
    }

    pub fn external_distance(&self) -> Option<f64> {
        (self.central_angle_radians < PI)
            .then(|| self.radius * (1.0 / (self.central_angle_radians / 2.0).cos() - 1.0))
    }

    pub fn middle_ordinate(&self) -> f64 {
        self.radius * (1.0 - (self.central_angle_radians / 2.0).cos())
    }

    pub(crate) fn segment_area(&self) -> f64 {
        self.radius.powi(2) * (self.central_angle_radians - self.central_angle_radians.sin()) / 2.0
    }
}
