// adapted from PROJ src/transformations/helmert.cpp, src/iso19111/operation/singleoperation.cpp and src/iso19111/io.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::GeocentricCoord;
use crate::iso19111::common::UnitOfMeasure;
use crate::iso19111::rounded_epoch_in_decimal_year;
use crate::projection::epsg_method::Parameters;
use crate::{Error, ProjErrorCode};

const X_AXIS_TRANSLATION: u32 = 8605;
const Y_AXIS_TRANSLATION: u32 = 8606;
const Z_AXIS_TRANSLATION: u32 = 8607;
const X_AXIS_ROTATION: u32 = 8608;
const Y_AXIS_ROTATION: u32 = 8609;
const Z_AXIS_ROTATION: u32 = 8610;
const SCALE_DIFFERENCE: u32 = 8611;
const RATE_X_AXIS_TRANSLATION: u32 = 1040;
const RATE_Y_AXIS_TRANSLATION: u32 = 1041;
const RATE_Z_AXIS_TRANSLATION: u32 = 1042;
const RATE_X_AXIS_ROTATION: u32 = 1043;
const RATE_Y_AXIS_ROTATION: u32 = 1044;
const RATE_Z_AXIS_ROTATION: u32 = 1045;
const RATE_SCALE_DIFFERENCE: u32 = 1046;
const REFERENCE_EPOCH: u32 = 1047;
const TRANSFORMATION_REFERENCE_EPOCH: u32 = 1049;
const ORDINATE_1_OF_EVALUATION_POINT: u32 = 8617;
const ORDINATE_2_OF_EVALUATION_POINT: u32 = 8618;
const ORDINATE_3_OF_EVALUATION_POINT: u32 = 8667;

// EPSG unit 1029, the year, converts reference epochs and rates to seconds with this factor
pub(crate) const SECONDS_PER_YEAR: f64 = 31_556_925.445;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RotationConvention {
    PositionVector,
    CoordinateFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RotationForm {
    SmallAngle,
    Exact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HelmertTerms {
    Translation,
    SevenParameter(RotationConvention, RotationForm),
    TimeDependent(RotationConvention),
    TimeSpecific(RotationConvention),
    MolodenskyBadekas(RotationConvention),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct HelmertParameters {
    translation: [f64; 3],
    rotation: [f64; 3],
    scale_difference: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct HelmertRates {
    per_year: HelmertParameters,
    reference_epoch: f64,
}

pub(crate) struct ProjHelmertStep {
    pub(crate) name: &'static str,
    pub(crate) exact: bool,
    // metres, arc-seconds and parts per million, their rates per year, and years
    pub(crate) values: Vec<(&'static str, f64)>,
    pub(crate) convention: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Helmert {
    method_code: u32,
    // helmert.cpp keeps the Molodensky-Badekas evaluation point added into this translation
    reference: HelmertParameters,
    rates: Option<HelmertRates>,
    evaluation_point: [f64; 3],
    epsg_translation: [f64; 3],
    convention: RotationConvention,
    rotation_form: RotationForm,
    time_specific_reference_epoch_seconds: Option<f64>,
}

fn read_vector(parameters: &Parameters, codes: [u32; 3]) -> Result<[f64; 3], Error> {
    Ok([
        parameters.get(codes[0])?,
        parameters.get(codes[1])?,
        parameters.get(codes[2])?,
    ])
}

fn read_reference(
    parameters: &Parameters,
    terms: HelmertTerms,
) -> Result<HelmertParameters, Error> {
    let translation = read_vector(
        parameters,
        [X_AXIS_TRANSLATION, Y_AXIS_TRANSLATION, Z_AXIS_TRANSLATION],
    )?;
    if terms == HelmertTerms::Translation {
        return Ok(HelmertParameters {
            translation,
            rotation: [0.0; 3],
            scale_difference: 0.0,
        });
    }
    Ok(HelmertParameters {
        translation,
        rotation: read_vector(
            parameters,
            [X_AXIS_ROTATION, Y_AXIS_ROTATION, Z_AXIS_ROTATION],
        )?,
        scale_difference: parameters.get(SCALE_DIFFERENCE)?,
    })
}

fn read_rates(parameters: &Parameters) -> Result<HelmertRates, Error> {
    let translation_per_second = read_vector(
        parameters,
        [
            RATE_X_AXIS_TRANSLATION,
            RATE_Y_AXIS_TRANSLATION,
            RATE_Z_AXIS_TRANSLATION,
        ],
    )?;
    let rotation_per_second = read_vector(
        parameters,
        [
            RATE_X_AXIS_ROTATION,
            RATE_Y_AXIS_ROTATION,
            RATE_Z_AXIS_ROTATION,
        ],
    )?;
    Ok(HelmertRates {
        per_year: HelmertParameters {
            translation: translation_per_second.map(|rate| rate * SECONDS_PER_YEAR),
            rotation: rotation_per_second.map(|rate| rate * SECONDS_PER_YEAR),
            scale_difference: parameters.get(RATE_SCALE_DIFFERENCE)? * SECONDS_PER_YEAR,
        },
        reference_epoch: parameters.get(REFERENCE_EPOCH)? / SECONDS_PER_YEAR,
    })
}

pub(crate) fn is_at_reference_epoch(reference_seconds: f64, epoch: f64) -> bool {
    // the registry gives a reference epoch in seconds as the year times SECONDS_PER_YEAR, so the same product of the coordinate epoch compares exactly
    epoch * SECONDS_PER_YEAR == reference_seconds
}

fn transpose(matrix: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|row| std::array::from_fn(|column| matrix[column][row]))
}

impl Helmert {
    pub(super) fn from_epsg_parameters(
        parameters: &Parameters,
        terms: HelmertTerms,
    ) -> Result<Self, Error> {
        let reference = read_reference(parameters, terms)?;
        let rates = match terms {
            HelmertTerms::TimeDependent(_) => Some(read_rates(parameters)?),
            _ => None,
        };
        let time_specific_reference_epoch_seconds = match terms {
            HelmertTerms::TimeSpecific(_) => Some(parameters.get(TRANSFORMATION_REFERENCE_EPOCH)?),
            _ => None,
        };
        let evaluation_point = match terms {
            HelmertTerms::MolodenskyBadekas(_) => read_vector(
                parameters,
                [
                    ORDINATE_1_OF_EVALUATION_POINT,
                    ORDINATE_2_OF_EVALUATION_POINT,
                    ORDINATE_3_OF_EVALUATION_POINT,
                ],
            )?,
            _ => [0.0; 3],
        };
        // helmert.cpp refuses a scale difference of minus one million ppm or less, molobadekas does not check it
        let refused_scale = reference.scale_difference <= -1.0
            && !matches!(terms, HelmertTerms::MolodenskyBadekas(_));
        if refused_scale {
            return Err(parameters.unsupported_value(SCALE_DIFFERENCE, reference.scale_difference));
        }
        let (convention, rotation_form) = match terms {
            HelmertTerms::Translation => (
                RotationConvention::CoordinateFrame,
                RotationForm::SmallAngle,
            ),
            HelmertTerms::SevenParameter(convention, rotation_form) => (convention, rotation_form),
            HelmertTerms::TimeDependent(convention)
            | HelmertTerms::TimeSpecific(convention)
            | HelmertTerms::MolodenskyBadekas(convention) => (convention, RotationForm::SmallAngle),
        };
        let epsg_translation = reference.translation;
        Ok(Self {
            method_code: parameters.method_code,
            reference: HelmertParameters {
                translation: std::array::from_fn(|axis| {
                    reference.translation[axis] + evaluation_point[axis]
                }),
                ..reference
            },
            rates,
            evaluation_point,
            epsg_translation,
            convention,
            rotation_form,
            time_specific_reference_epoch_seconds,
        })
    }

    pub(crate) fn with_exact_rotation(self) -> Self {
        // helmert.cpp builds the exact rotation matrix for +exact in either convention and with rates
        Self {
            rotation_form: RotationForm::Exact,
            ..self
        }
    }

    pub(crate) fn proj_removes_step(&self) -> bool {
        // singleoperation.cpp writes only these terms as a bare helmert step, which io.cpp PROJStringFormatter::toString removes when every value is zero
        let bare_step = matches!(
            super::helmert_terms(self.method_code),
            Some(
                HelmertTerms::Translation
                    | HelmertTerms::SevenParameter(_, RotationForm::SmallAngle)
                    | HelmertTerms::TimeSpecific(_)
            )
        );
        bare_step
            && self.rates.is_none()
            && self.evaluation_point == [0.0; 3]
            && self.reference.translation == [0.0; 3]
            && self.reference.rotation == [0.0; 3]
            && self.reference.scale_difference == 0.0
    }

    pub(crate) fn proj_step(&self) -> ProjHelmertStep {
        // singleoperation.cpp exportToPROJStringGeneric's helmert and molobadekas steps
        let molodensky_badekas = matches!(
            super::helmert_terms(self.method_code),
            Some(HelmertTerms::MolodenskyBadekas(_))
        );
        let arc_second = UnitOfMeasure::arc_second().conversion_to_si;
        let parts_per_million = UnitOfMeasure::parts_per_million().conversion_to_si;
        let rotation = self.reference.rotation.map(|radians| radians / arc_second);
        let mut values = vec![
            ("x", self.epsg_translation[0]),
            ("y", self.epsg_translation[1]),
            ("z", self.epsg_translation[2]),
            ("rx", rotation[0]),
            ("ry", rotation[1]),
            ("rz", rotation[2]),
            ("s", self.reference.scale_difference / parts_per_million),
        ];
        if let Some(rates) = &self.rates {
            let rotation_rates = rates.per_year.rotation.map(|radians| radians / arc_second);
            values.extend([
                ("dx", rates.per_year.translation[0]),
                ("dy", rates.per_year.translation[1]),
                ("dz", rates.per_year.translation[2]),
                ("drx", rotation_rates[0]),
                ("dry", rotation_rates[1]),
                ("drz", rotation_rates[2]),
                ("ds", rates.per_year.scale_difference / parts_per_million),
                ("t_epoch", rates.reference_epoch),
            ]);
        }
        if molodensky_badekas {
            values.extend([
                ("px", self.evaluation_point[0]),
                ("py", self.evaluation_point[1]),
                ("pz", self.evaluation_point[2]),
            ]);
        }
        ProjHelmertStep {
            name: if molodensky_badekas {
                "molobadekas"
            } else {
                "helmert"
            },
            exact: self.rotation_form == RotationForm::Exact,
            values,
            convention: match self.convention {
                RotationConvention::PositionVector => "position_vector",
                RotationConvention::CoordinateFrame => "coordinate_frame",
            },
        }
    }

    pub(crate) fn proj_translation(&self) -> Option<[f64; 3]> {
        // singleoperation.cpp writes a geocentric translation as a helmert step of x, y and z only
        let translation_only =
            super::helmert_terms(self.method_code) == Some(HelmertTerms::Translation);
        translation_only.then_some(self.reference.translation)
    }

    pub(crate) fn is_time_specific(&self) -> bool {
        self.time_specific_reference_epoch_seconds.is_some()
    }

    fn refuse_other_epoch(&self, epoch: Option<f64>) -> Result<(), Error> {
        let (Some(reference_seconds), Some(epoch)) =
            (self.time_specific_reference_epoch_seconds, epoch)
        else {
            return Ok(());
        };
        if is_at_reference_epoch(reference_seconds, epoch) {
            return Ok(());
        }
        Err(Error::Proj {
            code: ProjErrorCode::CoordTransfmInvalidCoord,
            reason: format!(
                "EPSG method {} runs only at its transformation reference epoch {}, not at the coordinate epoch {epoch}",
                self.method_code,
                rounded_epoch_in_decimal_year(reference_seconds / SECONDS_PER_YEAR)
            ),
        })
    }

    fn parameters_at(&self, epoch: Option<f64>) -> HelmertParameters {
        let Some(rates) = &self.rates else {
            return self.reference;
        };
        // helmert.cpp takes the transformation's central epoch for a point without a time
        let elapsed_years = epoch.map_or(0.0, |epoch| epoch - rates.reference_epoch);
        HelmertParameters {
            translation: std::array::from_fn(|axis| {
                self.reference.translation[axis] + rates.per_year.translation[axis] * elapsed_years
            }),
            rotation: std::array::from_fn(|axis| {
                self.reference.rotation[axis] + rates.per_year.rotation[axis] * elapsed_years
            }),
            scale_difference: self.reference.scale_difference
                + rates.per_year.scale_difference * elapsed_years,
        }
    }

    fn rotation_matrix(&self, rotation: [f64; 3]) -> [[f64; 3]; 3] {
        let [omega, phi, kappa] = rotation;
        let coordinate_frame = match self.rotation_form {
            RotationForm::Exact => {
                let (sin_omega, cos_omega) = omega.sin_cos();
                let (sin_phi, cos_phi) = phi.sin_cos();
                let (sin_kappa, cos_kappa) = kappa.sin_cos();
                [
                    [
                        cos_phi * cos_kappa,
                        cos_omega * sin_kappa + sin_omega * sin_phi * cos_kappa,
                        sin_omega * sin_kappa - cos_omega * sin_phi * cos_kappa,
                    ],
                    [
                        -cos_phi * sin_kappa,
                        cos_omega * cos_kappa - sin_omega * sin_phi * sin_kappa,
                        sin_omega * cos_kappa + cos_omega * sin_phi * sin_kappa,
                    ],
                    [sin_phi, -sin_omega * cos_phi, cos_omega * cos_phi],
                ]
            }
            RotationForm::SmallAngle => {
                [[1.0, kappa, -phi], [-kappa, 1.0, omega], [phi, -omega, 1.0]]
            }
        };
        match self.convention {
            RotationConvention::CoordinateFrame => coordinate_frame,
            RotationConvention::PositionVector => transpose(coordinate_frame),
        }
    }

    pub fn forward(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        self.refuse_other_epoch(epoch)?;
        let parameters = self.parameters_at(epoch);
        let matrix = self.rotation_matrix(parameters.rotation);
        let scale = 1.0 + parameters.scale_difference;
        let [translation_x, translation_y, translation_z] = parameters.translation;
        let x = point.x - self.evaluation_point[0];
        let y = point.y - self.evaluation_point[1];
        let z = point.z - self.evaluation_point[2];
        Ok(GeocentricCoord {
            x: scale * (matrix[0][0] * x + matrix[0][1] * y + matrix[0][2] * z) + translation_x,
            y: scale * (matrix[1][0] * x + matrix[1][1] * y + matrix[1][2] * z) + translation_y,
            z: scale * (matrix[2][0] * x + matrix[2][1] * y + matrix[2][2] * z) + translation_z,
        })
    }

    pub fn inverse(
        &self,
        point: GeocentricCoord,
        epoch: Option<f64>,
    ) -> Result<GeocentricCoord, Error> {
        self.refuse_other_epoch(epoch)?;
        let parameters = self.parameters_at(epoch);
        let matrix = self.rotation_matrix(parameters.rotation);
        let scale = 1.0 + parameters.scale_difference;
        let [translation_x, translation_y, translation_z] = parameters.translation;
        let x = (point.x - translation_x) / scale;
        let y = (point.y - translation_y) / scale;
        let z = (point.z - translation_z) / scale;
        Ok(GeocentricCoord {
            x: (matrix[0][0] * x + matrix[1][0] * y + matrix[2][0] * z) + self.evaluation_point[0],
            y: (matrix[0][1] * x + matrix[1][1] * y + matrix[2][1] * z) + self.evaluation_point[1],
            z: (matrix[0][2] * x + matrix[1][2] * y + matrix[2][2] * z) + self.evaluation_point[2],
        })
    }
}
