// adapted from PROJ src/transformations/vgridshift.cpp and src/iso19111/operation/singleoperation.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::grid::outside_grid;
use super::vertical::VerticalShiftGridSet;
use super::{
    GridFile, GridListMember, NULL_GRID, finite_input, grid_list_entries, list_member_grid,
    registered_grid, required_grid,
};
use crate::iso19111::method_and_parameter_codes::{
    METHOD_VERTCON, PARAMETER_GEOID_CORRECTION_FILE, PARAMETER_GEOID_MODEL_DIFFERENCE_FILE,
    PARAMETER_VERTICAL_OFFSET_FILE, is_geographic_3d_to_gravity_related_height,
    regular_vertical_grid_offset_sign,
};
use crate::projection::epsg_method::LambdaPhi;
use crate::projection::epsg_method::math::prepare_angular_input;
use crate::{Error, GeodeticCoord};

pub struct VerticalGridShift {
    // grids.cpp pj_vgrid_init's list, searched in order
    grids: Vec<GridListMember<VerticalShiftGridSet>>,
    // the grid names, for errors
    list: String,
    multiplier: f64,
    epsg_forward_is_proj_inverse: bool,
}

fn reject_huge_height(height: f64) -> Result<(), Error> {
    // fwd.cpp fwd_prepare and inv.cpp inv_prepare turn a HUGE_VAL height into an error
    if height == f64::INFINITY {
        return Err(Error::ProjectionError("height is infinite".into()));
    }
    Ok(())
}

impl VerticalGridShift {
    fn value(&self, point: LambdaPhi) -> Result<f64, Error> {
        // vgridshift.cpp leaves the height unchanged when +grids opened no grid
        if self.grids.is_empty() {
            return Ok(0.0);
        }
        // grids.cpp read_vgrid_value refuses NaN coordinates before it searches the list
        if point.lambda.is_nan() || point.phi.is_nan() {
            return Err(outside_grid(&self.list, point));
        }
        let member = self
            .grids
            .iter()
            .find(|member| match member {
                GridListMember::Null => true,
                GridListMember::Grids(grids) => grids.covers(point),
            })
            .ok_or_else(|| outside_grid(&self.list, point))?;
        match member {
            GridListMember::Null => Ok(0.0),
            GridListMember::Grids(grids) => grids.value(point, self.multiplier),
        }
    }

    fn proj_forward(&self, longitude: f64, latitude: f64, height: f64) -> Result<f64, Error> {
        // vgridshift.cpp pj_vgridshift_forward_3d, after fwd.cpp fwd_prepare checks and wraps the input
        let point = prepare_angular_input(longitude, latitude)?;
        Ok(height + self.value(point)?)
    }

    fn proj_inverse(&self, longitude: f64, latitude: f64, height: f64) -> Result<f64, Error> {
        // vgridshift.cpp pj_vgridshift_reverse_3d
        let point = finite_input(GeodeticCoord {
            longitude,
            latitude,
            height,
        })?;
        Ok(height - self.value(point)?)
    }

    pub fn forward(&self, longitude: f64, latitude: f64, height: f64) -> Result<f64, Error> {
        reject_huge_height(height)?;
        if self.epsg_forward_is_proj_inverse {
            return self.proj_inverse(longitude, latitude, height);
        }
        self.proj_forward(longitude, latitude, height)
    }

    pub fn inverse(&self, longitude: f64, latitude: f64, height: f64) -> Result<f64, Error> {
        reject_huge_height(height)?;
        if self.epsg_forward_is_proj_inverse {
            return self.proj_forward(longitude, latitude, height);
        }
        self.proj_inverse(longitude, latitude, height)
    }
}

const VERTCON_GTX_NAMES: [&str; 3] = ["vertconw.gtx", "vertconc.gtx", "vertcone.gtx"];

pub(crate) fn proj_vertical_grid_shift(
    list: &str,
    multiplier: f64,
) -> Result<VerticalGridShift, Error> {
    // vgridshift.cpp for a vgridshift step written in a PROJ string, which opens +grids through grids.cpp pj_vgrid_init
    let mut grids = Vec::new();
    for entry in grid_list_entries(list) {
        if entry.name == NULL_GRID {
            grids.push(GridListMember::Null);
            continue;
        }
        let Some(grid) = list_member_grid(&entry)? else {
            continue;
        };
        let grid_set = grid
            .file
            .vertical_shift_grids(&grid.name)
            .map_err(|reason| {
                Error::GridError(format!(
                    "grid {} cannot serve vgridshift: {reason}",
                    grid.name
                ))
            })?;
        grids.push(GridListMember::Grids(grid_set));
    }
    // vgridshift.cpp deal_with_vertcon_gtx_hack: vertcon .gtx files store millimetres, and the .tif files that replace them metres
    let opens_vertcon_tif = multiplier == 0.001
        && VERTCON_GTX_NAMES.contains(&list)
        && registered_grid(list).is_some_and(|grid| grid.name.contains(".tif"));
    Ok(VerticalGridShift {
        grids,
        list: list.to_string(),
        multiplier: if opens_vertcon_tif { 1.0 } else { multiplier },
        epsg_forward_is_proj_inverse: false,
    })
}

pub(crate) enum VerticalGridMethod {
    GeoidModel,
    Vertcon,
    VerticalOffset { multiplier: f64 },
}

// proj.db's vertical grid methods that singleoperation.cpp Transformation::_exportToPROJString leaves unimplemented
const METHODS_WITHOUT_PROJ_STRING: &[(i32, &str)] = &[
    (1116, "Geographic3D to Depth (txt)"),
    (1121, "Geographic3D to Depth (gtx)"),
];

pub fn is_vertical_grid_method(method_code: i32, method_name: &str) -> bool {
    is_geographic_3d_to_gravity_related_height(method_code, method_name)
        || method_code == METHOD_VERTCON
        || regular_vertical_grid_offset_sign(method_code).is_some()
        || METHODS_WITHOUT_PROJ_STRING
            .iter()
            .any(|(code, _)| *code == method_code)
}

fn grid_file<'a>(grid_files: &[(i32, &'a str)], parameter_code: i32) -> Option<&'a str> {
    grid_files
        .iter()
        .find(|(code, _)| *code == parameter_code)
        .map(|(_, file_name)| *file_name)
}

pub(crate) fn vertical_method_and_grid_file<'a>(
    method_code: i32,
    method_name: &str,
    grid_files: &[(i32, &'a str)],
) -> Result<(VerticalGridMethod, &'a str), Error> {
    // the order of singleoperation.cpp Transformation::_exportToPROJString: geoid models, then VERTCON, then the other vertical offset methods
    let geoid_model = is_geographic_3d_to_gravity_related_height(method_code, method_name);
    let geoid_model_file =
        grid_file(grid_files, PARAMETER_GEOID_CORRECTION_FILE).filter(|_| geoid_model);
    if let Some(file_name) = geoid_model_file {
        return Ok((VerticalGridMethod::GeoidModel, file_name));
    }
    let vertcon_file = grid_file(grid_files, PARAMETER_VERTICAL_OFFSET_FILE)
        .filter(|_| method_code == METHOD_VERTCON);
    if let Some(file_name) = vertcon_file {
        return Ok((VerticalGridMethod::Vertcon, file_name));
    }
    if let Some(multiplier) = regular_vertical_grid_offset_sign(method_code) {
        let offset_file = grid_file(grid_files, PARAMETER_VERTICAL_OFFSET_FILE)
            .or_else(|| grid_file(grid_files, PARAMETER_GEOID_MODEL_DIFFERENCE_FILE));
        if let Some(file_name) = offset_file {
            return Ok((VerticalGridMethod::VerticalOffset { multiplier }, file_name));
        }
        return Err(Error::ProjectionError(format!(
            "EPSG method {method_code}: missing parameter {PARAMETER_VERTICAL_OFFSET_FILE} or {PARAMETER_GEOID_MODEL_DIFFERENCE_FILE}"
        )));
    }
    if method_code == METHOD_VERTCON {
        return Err(Error::ProjectionError(format!(
            "EPSG method {method_code}: missing parameter {PARAMETER_VERTICAL_OFFSET_FILE}"
        )));
    }
    if geoid_model {
        return Err(Error::ProjectionError(format!(
            "EPSG method {method_code}: missing parameter {PARAMETER_GEOID_CORRECTION_FILE}"
        )));
    }
    let without_proj_string = METHODS_WITHOUT_PROJ_STRING
        .iter()
        .find(|(code, _)| *code == method_code);
    if let Some((_, method_name)) = without_proj_string {
        return Err(Error::ProjectionError(format!(
            "EPSG method {method_code} {method_name:?} is not implemented, PROJ 9.9.0 has no PROJ string for it"
        )));
    }
    Err(Error::ProjectionError(format!(
        "EPSG method {method_code} is not a vertical grid method"
    )))
}

pub fn vertical_grid_transformation_from_epsg_method(
    method_code: i32,
    method_name: &str,
    grid_files: &[(i32, &str)],
) -> Result<VerticalGridShift, Error> {
    let (method, file_name) = vertical_method_and_grid_file(method_code, method_name, grid_files)?;
    let grid = required_grid(file_name)?;
    let unusable = |reason: String| {
        Error::GridError(format!(
            "grid {} cannot serve EPSG method {method_code}: {reason}",
            grid.name
        ))
    };
    let grids = grid
        .file
        .vertical_shift_grids(&grid.name)
        .map_err(unusable)?;
    let (multiplier, epsg_forward_is_proj_inverse) = match method {
        VerticalGridMethod::GeoidModel => {
            // singleoperation.cpp substitutePROJAlternativeGridNames throws for a geoid model file proj.db marks as inverse_direction
            if grid.file_applies_in_reverse {
                return Err(unusable(
                    "Inverse direction for Geographic3DToGravityRelatedHeight not supported".into(),
                ));
            }
            // singleoperation.cpp: the EPSG Geog3DToHeight is the reverse convention of PROJ
            (1.0, true)
        }
        VerticalGridMethod::Vertcon => {
            // vertcon .gtx files store millimetres and the .tif files metres, see singleoperation.cpp and vgridshift.cpp deal_with_vertcon_gtx_hack
            let multiplier = if matches!(grid.file, GridFile::GeoTiff(_)) {
                1.0
            } else {
                0.001
            };
            (multiplier, grid.file_applies_in_reverse)
        }
        VerticalGridMethod::VerticalOffset { multiplier } => {
            (multiplier, grid.file_applies_in_reverse)
        }
    };
    Ok(VerticalGridShift {
        grids: vec![GridListMember::Grids(grids)],
        list: grid.name,
        multiplier,
        epsg_forward_is_proj_inverse,
    })
}
