// adapted from PROJ src/projections/ob_tran.cpp (ob_tran_target_params, PJ_PROJECTION(ob_tran)), src/projections/latlong.cpp, src/conversions/geocent.cpp, src/conversions/unitconvert.cpp (forward_2d, reverse_2d), src/conversions/axisswap.cpp and src/transformations/affine.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::projection_options_without_epsg_method::{
    oblique_mercator_link, transverse_mercator_link,
};
use super::{
    CoordinateUnits, METHOD_KROVAK_MODIFIED_NORTH_ORIENTATED, METHOD_KROVAK_NORTH_ORIENTATED,
    NotExecutable, NotExecutableKind, PipelineStep, StepOperation, StepParameter, krovak_axes,
    krovak_setup, refused, step_ellipsoid, step_operator,
};
use crate::iso19111::proj_name_has_epsg_method;
use crate::projection::by_proj_name::SetupError;
use crate::projection::epsg_method::options_without_epsg_method::{
    krovak_classic, new_zealand_map_grid_classic,
};
use crate::projection::epsg_method::{ClassicProjection, LambdaPhi};
use crate::{Coord, Error, Geographic, ProjErrorCode, Projection};

pub(crate) struct RotatedProjection {
    // the fwd and inv of the PJ ob_tran.cpp rotates, which it calls without the preparation and finalization of fwd.cpp and inv.cpp
    pub(crate) link: Box<dyn ClassicProjection + Send + Sync>,
    pub(crate) right: CoordinateUnits,
}

// latlong.cpp's and geocent.cpp's fwd and inv
struct Identity;

impl ClassicProjection for Identity {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        Ok(Coord::new(lp.lambda, lp.phi))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: xy.x,
            phi: xy.y,
        })
    }
}

struct EpsgMethodLink {
    projection: Box<dyn Projection + Send + Sync>,
    a: f64,
}

impl ClassicProjection for EpsgMethodLink {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let xy = self
            .projection
            .forward(Geographic::new(lp.lambda.to_degrees(), lp.phi.to_degrees()))?;
        // rotated_projection leaves +lon_0, +x_0 and +y_0 out of the EPSG method projection, so this is its fwd in units of the semi-major axis
        Ok(Coord::new(xy.x / self.a, xy.y / self.a))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let geographic = self
            .projection
            .inverse(Coord::new(xy.x * self.a, xy.y * self.a))?;
        Ok(LambdaPhi {
            lambda: geographic.lon.to_radians(),
            phi: geographic.lat.to_radians(),
        })
    }
}

struct UnitConvertLink {
    horizontal_factor: f64,
}

impl ClassicProjection for UnitConvertLink {
    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        // unitconvert.cpp forward_2d converts x and y alone
        Ok(Coord::new(
            lp.lambda * self.horizontal_factor,
            lp.phi * self.horizontal_factor,
        ))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        Ok(LambdaPhi {
            lambda: xy.x / self.horizontal_factor,
            phi: xy.y / self.horizontal_factor,
        })
    }
}

struct OperationLink {
    operation: StepOperation,
}

impl OperationLink {
    fn planar(&self, x: f64, y: f64, forward: bool) -> Result<[f64; 2], Error> {
        // the 2D fwd and inv of cart.cpp, affine.cpp, molodensky.cpp, axisswap.cpp and helmert.cpp run with a zero height and time
        let mut stacks: [Vec<f64>; 4] = Default::default();
        let [x, y, _, _] = self
            .operation
            .apply([x, y, 0.0, 0.0], forward, &mut stacks)?;
        Ok([x, y])
    }
}

impl ClassicProjection for OperationLink {
    fn has_inverse(&self) -> bool {
        self.operation.has_inverse()
    }

    fn forward(&self, lp: LambdaPhi) -> Result<Coord, Error> {
        let [x, y] = self.planar(lp.lambda, lp.phi, true)?;
        Ok(Coord::new(x, y))
    }

    fn inverse(&self, xy: Coord) -> Result<LambdaPhi, Error> {
        let [lambda, phi] = self.planar(xy.x, xy.y, false)?;
        Ok(LambdaPhi { lambda, phi })
    }
}

struct WithoutForwardAndInverse {
    name: String,
}

impl ClassicProjection for WithoutForwardAndInverse {
    fn has_forward(&self) -> bool {
        false
    }

    fn has_inverse(&self) -> bool {
        false
    }

    fn forward(&self, _lp: LambdaPhi) -> Result<Coord, Error> {
        // ob_tran.cpp leaves its fwd unset over a PJ without one, and pj_fwd then fails with PROJ_ERR_OTHER_NO_INVERSE_OP
        Err(Error::Proj {
            code: ProjErrorCode::OtherNoInverseOp,
            reason: format!("ob_tran of {} has no forward operation", self.name),
        })
    }

    fn inverse(&self, _xy: Coord) -> Result<LambdaPhi, Error> {
        Err(Error::Proj {
            code: ProjErrorCode::OtherNoInverseOp,
            reason: format!("ob_tran of {} has no inverse operation", self.name),
        })
    }
}

fn operation_link(
    name: &str,
    operation: StepOperation,
) -> Box<dyn ClassicProjection + Send + Sync> {
    // axisswap.cpp maps a 2D fwd and inv for two axes only, and runs a plain swap of x and y in fwd4d
    let planar_axis_swap = matches!(
        &operation,
        StepOperation::AxisSwap(axis_swap)
            if axis_swap.axes.len() == 2 && !(axis_swap.axes == [1, 0] && axis_swap.signs == [1.0, 1.0])
    );
    match operation {
        StepOperation::LongitudeLatitude => Box::new(Identity),
        // geocent.cpp's fwd and inv leave the cartesian conversion to fwd_finalize and inv_prepare
        StepOperation::Cart(_) if name == "geocent" => Box::new(Identity),
        StepOperation::UnitConvert {
            horizontal_factor, ..
        } => Box::new(UnitConvertLink { horizontal_factor }),
        StepOperation::AxisSwap(_) if planar_axis_swap => Box::new(OperationLink { operation }),
        StepOperation::Cart(_)
        | StepOperation::Affine(_)
        | StepOperation::Molodensky(_)
        | StepOperation::PlanarHelmert(_) => Box::new(OperationLink { operation }),
        // affine.cpp's geogoffset sets a 2D fwd and inv, where gridshift.cpp and hgridshift.cpp leave them unset
        StepOperation::GridShift(_) if name == "geogoffset" => {
            Box::new(OperationLink { operation })
        }
        _ => Box::new(WithoutForwardAndInverse {
            name: name.to_string(),
        }),
    }
}

fn krovak_link(
    step: &PipelineStep,
    method_code: u32,
) -> Result<Box<dyn ClassicProjection + Send + Sync>, NotExecutable> {
    let setup = krovak_setup(step)?;
    krovak_classic(
        method_code,
        setup.latitude_of_origin,
        setup.scale_factor,
        &setup.origin,
        krovak_axes(step),
    )
    .map_err(|error| refused(step, &error.to_string()))
}

fn link_setting_its_origin(
    step: &PipelineStep,
) -> Option<Result<Box<dyn ClassicProjection + Send + Sync>, NotExecutable>> {
    // the setups of these set their own lam0, x0, y0 or a, which ob_tran.cpp skips by calling their fwd and inv alone
    match step.name.as_str() {
        "utm" => Some(transverse_mercator_link(step)),
        "omerc" => Some(oblique_mercator_link(step)),
        "krovak" => Some(krovak_link(step, METHOD_KROVAK_NORTH_ORIENTATED)),
        "mod_krovak" => Some(krovak_link(step, METHOD_KROVAK_MODIFIED_NORTH_ORIENTATED)),
        "nzmg" => Some(Ok(new_zealand_map_grid_classic())),
        _ => None,
    }
}

fn setup_error(error: NotExecutable) -> SetupError {
    match error.kind {
        // ob_tran.cpp refuses a rotated projection whose setup fails with PROJ_ERR_INVALID_OP_ILLEGAL_ARG_VALUE, whatever error code that setup set
        NotExecutableKind::NoProjImplementation | NotExecutableKind::Refused(_) => {
            SetupError::Refused(error.reason)
        }
        NotExecutableKind::Unported | NotExecutableKind::MissingGrid => {
            SetupError::Unported(error.reason)
        }
    }
}

// fwd.cpp and inv.cpp apply these around a projection, where the EPSG method projections apply them inside
const ORIGIN_PARAMETERS: [&str; 3] = ["lon_0", "x_0", "y_0"];

pub(crate) fn rotated_projection(
    parameters: &[StepParameter],
) -> Result<RotatedProjection, SetupError> {
    if !parameters.iter().any(|parameter| parameter.key == "o_proj") {
        return Err(SetupError::MissingArgument(
            "Missing parameter: o_proj".to_string(),
        ));
    }
    // ob_tran.cpp ob_tran_target_params gives the rotated projection every parameter of the step, its first +o_proj= as +proj=
    let position = parameters
        .iter()
        .position(|parameter| parameter.key == "o_proj" && !parameter.value.is_empty())
        .ok_or_else(|| SetupError::Refused("Projection to be rotated is unknown".to_string()))?;
    let name = parameters[position].value.clone();
    if name == "ob_tran" {
        return Err(SetupError::MissingArgument(
            "Failed to find projection to be rotated".to_string(),
        ));
    }
    // pipeline.cpp refuses a pipeline without a +step, and io.cpp keeps every +step out of the parameters of an ob_tran step
    if name == "pipeline" {
        return Err(SetupError::Refused(
            "Projection to be rotated is unknown".to_string(),
        ));
    }
    let mut rotated = PipelineStep {
        parameters: parameters
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != position)
            .map(|(_, parameter)| parameter.clone())
            .collect(),
        name,
        inverted: false,
    };
    if let Some(link) = link_setting_its_origin(&rotated) {
        return Ok(RotatedProjection {
            link: link.map_err(setup_error)?,
            right: CoordinateUnits::Projected,
        });
    }
    if proj_name_has_epsg_method(&rotated.name) {
        rotated
            .parameters
            .retain(|parameter| !ORIGIN_PARAMETERS.contains(&parameter.key.as_str()));
    }
    let operator = step_operator(&rotated).map_err(setup_error)?;
    let link: Box<dyn ClassicProjection + Send + Sync> = match operator.operation {
        StepOperation::Projection(projection) => Box::new(EpsgMethodLink {
            projection,
            a: step_ellipsoid(&rotated).map_err(setup_error)?.a,
        }),
        StepOperation::ProjNamedProjection(projection) => {
            match projection.into_classic_projection() {
                Some(link) => link,
                None => Box::new(WithoutForwardAndInverse {
                    name: rotated.name.clone(),
                }),
            }
        }
        operation => operation_link(&rotated.name, operation),
    };
    Ok(RotatedProjection {
        link,
        right: operator.right,
    })
}
