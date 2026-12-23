use projicio_core::Transform;
use projicio_core::iso19111::Crs;
use projicio_core::iso19111::coordinate_system::AxisDirection;
use projicio_core::iso19111::crs::ProjectedCrs;

use crate::{Error, ProjectedGrid};

pub fn projected_crs(crs_text: &str) -> Result<ProjectedCrs, Error> {
    let crs =
        Crs::from_user_input(crs_text).map_err(|error| Error::UnreadCrs(error.to_string()))?;
    let Crs::Projected(projected) = crs else {
        return Err(Error::NotProjected(crs.name().to_string()));
    };
    let axes = &projected.coordinate_system.axes;
    let directions: Vec<AxisDirection> = axes.iter().map(|axis| axis.direction).collect();
    let points_east_and_north = directions.len() == 2
        && directions.contains(&AxisDirection::East)
        && directions.contains(&AxisDirection::North);
    if !points_east_and_north {
        return Err(Error::AxesNotEastAndNorth(projected.name.clone()));
    }
    Ok(projected)
}

impl ProjectedGrid {
    pub fn of_crs(crs_text: &str) -> Result<Self, Error> {
        let geographic = Crs::from((*projected_crs(crs_text)?.base_crs).clone()).to_projjson();
        let to_geographic = Transform::new(crs_text, &geographic)
            .map_err(|error| Error::UnreadCrs(error.to_string()))?;
        Self::new(to_geographic)
    }
}
