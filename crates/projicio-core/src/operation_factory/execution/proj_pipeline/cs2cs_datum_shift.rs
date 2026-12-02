// adapted from PROJ src/create.cpp (cs2cs_emulation_setup), src/datum_set.cpp (pj_datum_set), src/datums.cpp (pj_datums), src/fwd.cpp (fwd_prepare) and src/inv.cpp (inv_prepare, inv_finalize) (MIT), see LICENSES/PROJ-MIT.txt

use super::{
    CoordinateUnits, METHOD_NTV2, NotExecutable, PARAMETER_LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
    PipelineStep, StepParameter, coordinate_error, geocentric_helmert, grid_not_executable,
    has_huge_value, parsed_number, refused, step_ellipsoid, unported,
};
use crate::datum_transformation::geographic_helmert;
use crate::horizontal_shift_grid::{
    VerticalGridShift, grid_transformation_from_epsg_method, is_grid_list, proj_vertical_grid_shift,
};
use crate::projection::epsg_method::math::prepare_angular_input;
use crate::{
    DatumTransformation, Ellipsoid, Error, GeocentricCoord, GeodeticCoord, Helmert,
    geocentric_transformation_from_epsg_method,
};

struct ProjDatum {
    name: &'static str,
    parameter_key: &'static str,
    parameter_value: &'static str,
    ellipsoid: &'static str,
}

// datums.cpp pj_datums
const PROJ_DATUMS: [ProjDatum; 10] = [
    ProjDatum {
        name: "WGS84",
        parameter_key: "towgs84",
        parameter_value: "0,0,0",
        ellipsoid: "WGS84",
    },
    ProjDatum {
        name: "GGRS87",
        parameter_key: "towgs84",
        parameter_value: "-199.87,74.79,246.62",
        ellipsoid: "GRS80",
    },
    ProjDatum {
        name: "NAD83",
        parameter_key: "towgs84",
        parameter_value: "0,0,0",
        ellipsoid: "GRS80",
    },
    ProjDatum {
        name: "NAD27",
        parameter_key: "nadgrids",
        parameter_value: "@conus,@alaska,@ntv2_0.gsb,@ntv1_can.dat",
        ellipsoid: "clrk66",
    },
    ProjDatum {
        name: "potsdam",
        parameter_key: "nadgrids",
        parameter_value: "@BETA2007.gsb",
        ellipsoid: "bessel",
    },
    ProjDatum {
        name: "carthage",
        parameter_key: "towgs84",
        parameter_value: "-263.0,6.0,431.0",
        ellipsoid: "clrk80ign",
    },
    ProjDatum {
        name: "hermannskogel",
        parameter_key: "towgs84",
        parameter_value: "577.326,90.129,463.919,5.137,1.474,5.297,2.4232",
        ellipsoid: "bessel",
    },
    ProjDatum {
        name: "ire65",
        parameter_key: "towgs84",
        parameter_value: "482.530,-130.596,564.557,-1.042,-0.214,-0.631,8.15",
        ellipsoid: "mod_airy",
    },
    ProjDatum {
        name: "nzgd49",
        parameter_key: "towgs84",
        parameter_value: "59.47,-5.04,187.44,0.47,-0.1,1.024,-4.5993",
        ellipsoid: "intl",
    },
    ProjDatum {
        name: "OSGB36",
        parameter_key: "towgs84",
        parameter_value: "446.448,-125.157,542.060,0.1502,0.2470,0.8421,-20.4894",
        ellipsoid: "airy",
    },
];

pub(super) fn with_datum_parameters(step: &PipelineStep) -> Result<PipelineStep, NotExecutable> {
    // datum_set.cpp pj_datum_set appends the datum's ellipsoid and parameter after the step's own, which pj_param reads first
    let Some(name) = step.value("datum") else {
        return Ok(step.clone());
    };
    let datum = PROJ_DATUMS
        .iter()
        .find(|datum| datum.name == name)
        .ok_or_else(|| refused(step, "Unknown value for datum"))?;
    let mut expanded = step.clone();
    // step_ellipsoid reads every +ellps given, where ell_set.cpp reads only the first
    if !step.has("ellps") {
        expanded.parameters.push(StepParameter {
            key: "ellps".to_string(),
            value: datum.ellipsoid.to_string(),
        });
    }
    expanded.parameters.push(StepParameter {
        key: datum.parameter_key.to_string(),
        value: datum.parameter_value.to_string(),
    });
    Ok(expanded)
}

const DATUM_KEYS: [&str; 4] = ["datum", "towgs84", "nadgrids", "geoidgrids"];

pub(super) fn without_datum_parameters(step: &PipelineStep) -> PipelineStep {
    let mut operator_step = step.clone();
    operator_step
        .parameters
        .retain(|parameter| !DATUM_KEYS.contains(&parameter.key.as_str()));
    operator_step
}

pub(super) fn towgs84_values(step: &PipelineStep) -> Result<[f64; 7], NotExecutable> {
    // datum_set.cpp pj_datum_set reads up to seven numbers from +towgs84, and none when +nadgrids is given
    let mut values = [0.0; 7];
    if step.has("nadgrids") {
        return Ok(values);
    }
    let Some(text) = step.value("towgs84") else {
        return Ok(values);
    };
    for (value, word) in values.iter_mut().zip(text.split(',')) {
        *value = parsed_number(step, "towgs84", word)?;
    }
    Ok(values)
}

pub(super) struct Cs2csDatumShift {
    // from WGS 84 to the step's datum in fwd.cpp fwd_prepare, and back in inv.cpp inv_finalize
    horizontal: Option<Box<dyn DatumTransformation + Send + Sync>>,
    helmert: Option<Helmert>,
    vertical: Option<VerticalGridShift>,
}

impl Cs2csDatumShift {
    pub(super) fn new(step: &PipelineStep) -> Result<Self, NotExecutable> {
        const METHOD_GEOCENTRIC_TRANSLATIONS: u32 = 1031;
        let non_empty = |key: &str| step.value(key).filter(|value| !value.is_empty());
        let vertical = match non_empty("geoidgrids") {
            Some(grids) if is_grid_list(grids) => {
                return Err(unported(step, "a list of +geoidgrids is not ported"));
            }
            // vgridshift.cpp multiplies by -1 without +multiplier, which create.cpp does not give
            Some(grids) => {
                Some(proj_vertical_grid_shift(grids, -1.0).map_err(grid_not_executable)?)
            }
            None => None,
        };
        let without_horizontal = |vertical| Self {
            horizontal: None,
            helmert: None,
            vertical,
        };
        // create.cpp ignores +towgs84 when +nadgrids names grids
        if let Some(grids) = non_empty("nadgrids") {
            let grid_shift = grid_transformation_from_epsg_method(
                METHOD_NTV2,
                &[(PARAMETER_LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE, grids)],
                &Ellipsoid::GRS80,
                &Ellipsoid::GRS80,
                None,
            )
            .map_err(grid_not_executable)?;
            return Ok(Self {
                horizontal: Some(grid_shift),
                helmert: None,
                vertical,
            });
        }
        let Some(towgs84) = step.value("towgs84") else {
            return Ok(without_horizontal(vertical));
        };
        let ellipsoid = step_ellipsoid(step)?;
        let geocent = step.name == "geocent";
        if towgs84_values(step)? == [0.0; 7] {
            // create.cpp changes the ellipsoid of a null shift through geocentric coordinates, except on WGS 84 or for geocent
            let wgs84 = (ellipsoid.a - 6378137.0).abs() < 1e-8
                && (ellipsoid.e2() - 0.0066943799901413).abs() < 1e-15;
            if wgs84 || geocent {
                return Ok(without_horizontal(vertical));
            }
            let no_shift = geocentric_transformation_from_epsg_method(
                METHOD_GEOCENTRIC_TRANSLATIONS,
                &[(8605, 0.0), (8606, 0.0), (8607, 0.0)],
            )
            .map_err(|error| refused(step, &error.to_string()))?;
            return Ok(Self {
                horizontal: Some(
                    geographic_helmert(no_shift, &ellipsoid, &Ellipsoid::WGS84)
                        .map_err(|error| refused(step, &error.to_string()))?,
                ),
                helmert: None,
                vertical,
            });
        }
        // create.cpp builds no WGS 84 cart step for geocent, and fwd.cpp then runs the helmert on angles
        if geocent {
            return Err(unported(step, "+towgs84 on geocent is not ported"));
        }
        let helmert = geocentric_helmert(&PipelineStep {
            name: "helmert".to_string(),
            inverted: false,
            parameters: vec![
                StepParameter {
                    key: "exact".to_string(),
                    value: String::new(),
                },
                StepParameter {
                    key: "towgs84".to_string(),
                    value: towgs84.to_string(),
                },
                StepParameter {
                    key: "convention".to_string(),
                    value: "position_vector".to_string(),
                },
            ],
        })?;
        Ok(Self {
            horizontal: Some(
                geographic_helmert(helmert.clone(), &ellipsoid, &Ellipsoid::WGS84)
                    .map_err(|error| refused(step, &error.to_string()))?,
            ),
            helmert: Some(helmert),
            vertical,
        })
    }

    fn is_empty(&self) -> bool {
        self.horizontal.is_none() && self.vertical.is_none()
    }

    pub(super) fn time_for_helmert(&self, point: [f64; 4]) -> [f64; 4] {
        // fwd.cpp fwd_prepare and inv.cpp inv_prepare give a point without a time the time 0 before a +towgs84 helmert
        let [x, y, z, time] = point;
        if self.helmert.is_some() && time == f64::INFINITY {
            return [x, y, z, 0.0];
        }
        point
    }

    pub(super) fn forward_prepared(
        &self,
        point: [f64; 4],
        input: CoordinateUnits,
    ) -> Result<[f64; 4], Error> {
        // fwd.cpp fwd_prepare shifts after its coordinate checks and longitude wrapping, before taking off +pm and +lon_0
        if self.is_empty() {
            return Ok(point);
        }
        if has_huge_value(&point) {
            return Err(coordinate_error("HUGE_VAL coordinate"));
        }
        let point = self.time_for_helmert(point);
        match (input, &self.helmert) {
            (CoordinateUnits::Radians, _) => self.shifted_from_wgs84(point),
            (CoordinateUnits::Cartesian, Some(helmert)) => {
                let [x, y, z, time] = point;
                let shifted = helmert.inverse(GeocentricCoord { x, y, z }, None)?;
                Ok([shifted.x, shifted.y, shifted.z, time])
            }
            _ => Ok(point),
        }
    }

    fn shifted_from_wgs84(
        &self,
        [longitude, latitude, height, time]: [f64; 4],
    ) -> Result<[f64; 4], Error> {
        let prepared = prepare_angular_input(longitude, latitude)?;
        let wgs84 = GeodeticCoord {
            longitude: prepared.lambda,
            latitude: prepared.phi,
            height,
        };
        let local = match &self.horizontal {
            Some(shift) => shift.inverse(wgs84, None)?,
            None => wgs84,
        };
        let height = match &self.vertical {
            Some(shift) => shift.forward(local.longitude, local.latitude, local.height)?,
            None => local.height,
        };
        Ok([local.longitude, local.latitude, height, time])
    }

    pub(super) fn inverse_finalized(
        &self,
        point: [f64; 4],
        output: CoordinateUnits,
    ) -> Result<[f64; 4], Error> {
        // inv.cpp inv_finalize shifts after adding back +pm and +lon_0
        if output != CoordinateUnits::Radians || self.is_empty() {
            return Ok(point);
        }
        let [longitude, latitude, height, time] = point;
        let height = match &self.vertical {
            Some(shift) => shift.inverse(longitude, latitude, height)?,
            None => height,
        };
        let local = GeodeticCoord {
            longitude,
            latitude,
            height,
        };
        let wgs84 = match &self.horizontal {
            Some(shift) => shift.forward(local, None)?,
            None => local,
        };
        Ok([wgs84.longitude, wgs84.latitude, wgs84.height, time])
    }
}
