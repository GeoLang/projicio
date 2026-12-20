// adapted from PROJ src/grids.cpp, src/fwd.cpp and src/iso19111/operation/singleoperation.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::{
    InterpolationCrs, grid_transformation_from_epsg_method, interpolation_crs_side,
    method_and_grid_file,
};
use crate::iso19111::Crs;
use crate::iso19111::authority_factory::{
    create_coordinate_reference_system, create_coordinate_reference_system_of,
};
use crate::registry::{self, OperationCode, OperationKind};
use crate::{DatumTransformation, Ellipsoid, Error};

pub struct EpsgGridOperation {
    pub method_code: u32,
    // epsg's file names, by parameter code
    pub grid_files: Vec<(u32, &'static str)>,
    pub source_ellipsoid: Ellipsoid,
    pub target_ellipsoid: Ellipsoid,
    pub interpolation_crs: Option<InterpolationCrs>,
}

impl EpsgGridOperation {
    pub fn grid_file(&self) -> Result<&'static str, Error> {
        Ok(method_and_grid_file(self.method_code, &self.grid_files)?.1)
    }

    pub fn transformation(&self) -> Result<Box<dyn DatumTransformation + Send + Sync>, Error> {
        grid_transformation_from_epsg_method(
            self.method_code,
            &self.grid_files,
            &self.source_ellipsoid,
            &self.target_ellipsoid,
            self.interpolation_crs,
        )
    }
}

fn geographic_ellipsoid(crs: &Crs) -> Result<Ellipsoid, Error> {
    let geographic = crs
        .extract_geographic_crs()
        .ok_or_else(|| Error::ProjectionError(format!("{} is not a geographic CRS", crs.name())))?;
    Ok(Ellipsoid::from(geographic.datum().ellipsoid()))
}

pub fn epsg_grid_operation(code: u32) -> Result<EpsgGridOperation, Error> {
    let record = registry::coordinate_operation(OperationCode::Epsg(code)).ok_or_else(|| {
        Error::NoSuchAuthorityCode {
            kind: "coordinate operation",
            code: format!("EPSG:{code}"),
        }
    })?;
    let OperationKind::GridTransformation(parameters) = &record.kind else {
        return Err(Error::ProjectionError(format!(
            "EPSG:{code} is not a grid transformation"
        )));
    };
    let source = create_coordinate_reference_system_of(record.source_crs_code)?;
    let target = create_coordinate_reference_system_of(record.target_crs_code)?;
    let interpolation_crs = parameters
        .interpolation_crs_code
        .map(|interpolation_code| {
            interpolation_crs_side(
                &create_coordinate_reference_system(interpolation_code)?,
                &source,
                &target,
            )
        })
        .transpose()?;
    Ok(EpsgGridOperation {
        method_code: parameters.method.code,
        grid_files: parameters
            .grids
            .iter()
            .map(|grid| (grid.parameter_code, grid.file_name))
            .collect(),
        source_ellipsoid: geographic_ellipsoid(&source)?,
        target_ellipsoid: geographic_ellipsoid(&target)?,
        interpolation_crs,
    })
}
