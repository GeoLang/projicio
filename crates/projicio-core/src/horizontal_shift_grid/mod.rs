// adapted from PROJ src/grids.cpp, src/fwd.cpp and src/iso19111/operation/singleoperation.cpp (MIT), see LICENSES/PROJ-MIT.txt

mod defmodel;
mod deformation;
mod geotiff;
mod grid;
mod gridshift;
mod quadtree;
mod reader;
mod tinshift;
mod tinshift_gpkg;
mod vertical;
mod vgridshift;
mod xyzgridshift;

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::env;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::iso19111::authority_factory::{
    create_coordinate_reference_system, create_coordinate_reference_system_of,
};
use crate::iso19111::{Criterion, Crs};
use crate::projection::epsg_method::LambdaPhi;
use crate::projection::epsg_method::math::prepare_angular_input;
use crate::registry::{OperationCode, OperationKind};
use crate::{DatumTransformation, Ellipsoid, Error, GeodeticCoord, ProjErrorCode, registry};
pub(crate) use defmodel::DeformationModel;
use defmodel::MasterFile;
use deformation::velocity_grid_set;
pub(crate) use deformation::{
    DeformationTime, VelocityGridShift, VelocityGrids, east_north_up_velocity_grids,
    horizontal_and_vertical_velocity_grids,
};
use geotiff::{
    GenericShiftGridSet, GeoTiffRaster, generic_shift_grids, horizontal_shift_grids,
    vertical_shift_grids,
};
use grid::HorizontalShiftGridSet;
pub(crate) use gridshift::GridInterpolation;
pub use gridshift::HeightOffset;
use gridshift::HorizontalOffsetGrids;
pub(crate) use tinshift::TinShift;
use vertical::VerticalShiftGridSet;
pub(crate) use vgridshift::{
    VerticalGridMethod, proj_vertical_grid_shift, vertical_method_and_grid_file,
};
pub use vgridshift::{
    VerticalGridShift, is_vertical_grid_method, vertical_grid_transformation_from_epsg_method,
};
pub(crate) use xyzgridshift::GeocentricTranslationGrids;
use xyzgridshift::{ThreeBandGridList, translation_grid_set};

#[derive(Clone)]
enum GridFile {
    Ntv1Ntv2Ctable2(Arc<HorizontalShiftGridSet>),
    GeoTiff(Vec<Arc<GeoTiffRaster>>),
    Gtx(Arc<VerticalShiftGridSet>),
    Tin(Arc<TinShift>),
    DeformationModel(Arc<MasterFile>),
}

const TIN_FILE_REFUSED: &str = "it is a triangulation, which only the TIN methods read";
const DEFORMATION_MODEL_REFUSED: &str = "it is a deformation model master file, which only the New Zealand Deformation Model method reads";

impl GridFile {
    fn horizontal_shift_grids(&self, name: &str) -> Result<Arc<HorizontalShiftGridSet>, String> {
        match self {
            GridFile::Ntv1Ntv2Ctable2(grids) => Ok(Arc::clone(grids)),
            GridFile::GeoTiff(rasters) => horizontal_shift_grids(name, rasters).map(Arc::new),
            GridFile::Gtx(_) => {
                Err("it is a GTX grid of heights, and the method reads horizontal shifts".into())
            }
            GridFile::Tin(_) => Err(TIN_FILE_REFUSED.into()),
            GridFile::DeformationModel(_) => Err(DEFORMATION_MODEL_REFUSED.into()),
        }
    }

    fn generic_shift_grids(&self, name: &str) -> Result<GenericShiftGridSet, String> {
        match self {
            // grids.cpp GenericShiftGridSet::open opens GeoTIFF files only
            GridFile::Ntv1Ntv2Ctable2(_) => Err(
                "it is an NTv1, NTv2 or CTable2 grid, and the method reads GeoTIFF grids".into(),
            ),
            GridFile::GeoTiff(rasters) => Ok(generic_shift_grids(name, rasters)),
            GridFile::Gtx(_) => Err("it is a GTX grid, and the method reads GeoTIFF grids".into()),
            GridFile::Tin(_) => Err(TIN_FILE_REFUSED.into()),
            GridFile::DeformationModel(_) => Err(DEFORMATION_MODEL_REFUSED.into()),
        }
    }

    fn vertical_shift_grids(&self, name: &str) -> Result<Arc<VerticalShiftGridSet>, String> {
        match self {
            // grids.cpp VerticalShiftGridSet::open opens GTX and GeoTIFF files only
            GridFile::Ntv1Ntv2Ctable2(_) => Err(
                "it is an NTv1, NTv2 or CTable2 grid, and the method reads GTX or GeoTIFF grids"
                    .into(),
            ),
            GridFile::GeoTiff(rasters) => vertical_shift_grids(name, rasters).map(Arc::new),
            GridFile::Gtx(grids) => Ok(Arc::clone(grids)),
            GridFile::Tin(_) => Err(TIN_FILE_REFUSED.into()),
            GridFile::DeformationModel(_) => Err(DEFORMATION_MODEL_REFUSED.into()),
        }
    }
}

static GRIDS: RwLock<BTreeMap<String, GridFile>> = RwLock::new(BTreeMap::new());

pub fn register_bytes(name: &str, bytes: &[u8]) -> Result<(), Error> {
    if name.trim().is_empty() {
        return Err(Error::GridError("grid name must not be empty".into()));
    }
    let grid_file = reader::read_grid_file(name, bytes)
        .map_err(|reason| Error::GridError(format!("could not read grid {name:?}: {reason}")))?;
    match GRIDS.write().unwrap().entry(name.to_string()) {
        Entry::Occupied(_) => Err(Error::GridError(format!(
            "grid {name:?} was already registered, and a registered grid stays for the life of the process"
        ))),
        Entry::Vacant(slot) => {
            slot.insert(grid_file);
            Ok(())
        }
    }
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn register_file(name: &str, path: impl AsRef<Path>) -> Result<(), Error> {
    let path = path.as_ref();
    let bytes = std::fs::read(path).map_err(|error| {
        Error::GridError(format!(
            "could not read grid file {}: {error}",
            path.display()
        ))
    })?;
    register_bytes(name, &bytes)
}

pub fn is_registered(name: &str) -> bool {
    GRIDS.read().unwrap().contains_key(name)
}

pub fn registered() -> Vec<String> {
    GRIDS.read().unwrap().keys().cloned().collect()
}

struct AcceptedName<'a> {
    name: &'a str,
    // proj.db's grid_alternatives.inverse_direction, which covers proj's file names and not epsg's
    file_applies_in_reverse: bool,
}

fn accepted(file_name: &str) -> Vec<AcceptedName<'_>> {
    let Some(alternative) = registry::grid_alternative_for_file(file_name) else {
        return vec![AcceptedName {
            name: file_name,
            file_applies_in_reverse: false,
        }];
    };
    // factory.cpp DatabaseContext::lookForGridAlternative matches only epsg's original_grid_name
    let epsg_name_given = file_name == alternative.original_name;
    let mut names: Vec<AcceptedName<'_>> = Vec::new();
    let candidates = [
        alternative.proj_grid_name,
        alternative.old_proj_grid_name,
        epsg_name_given.then_some(alternative.original_name),
    ];
    for name in candidates.into_iter().flatten() {
        if names.iter().all(|accepted| accepted.name != name) {
            names.push(AcceptedName {
                name,
                file_applies_in_reverse: epsg_name_given
                    && alternative.inverse_direction
                    && name != alternative.original_name,
            });
        }
    }
    names
}

pub fn accepted_names(file_name: &str) -> Vec<String> {
    accepted(file_name)
        .into_iter()
        .map(|accepted| accepted.name.to_string())
        .collect()
}

struct RegisteredGrid {
    name: String,
    file: GridFile,
    file_applies_in_reverse: bool,
}

fn registered_grid(file_name: &str) -> Option<RegisteredGrid> {
    let grids = GRIDS.read().unwrap();
    accepted(file_name).into_iter().find_map(|accepted| {
        grids.get(accepted.name).map(|file| RegisteredGrid {
            name: accepted.name.to_string(),
            file: file.clone(),
            file_applies_in_reverse: accepted.file_applies_in_reverse,
        })
    })
}

static SEARCHES_PROJ_DIRECTORIES: AtomicBool = AtomicBool::new(false);

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn search_proj_directories() {
    SEARCHES_PROJ_DIRECTORIES.store(true, Ordering::Relaxed);
}

fn user_writable_directory() -> PathBuf {
    // filemanager.cpp proj_context_get_user_writable_directory
    if let Some(directory) =
        env::var_os("PROJ_USER_WRITABLE_DIRECTORY").filter(|value| !value.is_empty())
    {
        return PathBuf::from(directory);
    }
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("TEMP"))
            .map_or_else(|| PathBuf::from("c:/users"), PathBuf::from)
    } else if let Some(xdg_data_home) = env::var_os("XDG_DATA_HOME") {
        PathBuf::from(xdg_data_home)
    } else if let Some(home) = env::var_os("HOME") {
        match cfg!(target_os = "macos") {
            true => PathBuf::from(home).join("Library/Application Support"),
            false => PathBuf::from(home).join(".local/share"),
        }
    } else {
        PathBuf::from("/tmp")
    };
    base.join("proj")
}

fn proj_directories() -> Vec<PathBuf> {
    // filemanager.cpp pj_get_default_searchpaths
    let mut directories = Vec::new();
    let skips_user_directory = env::var_os("PROJ_SKIP_READ_USER_WRITABLE_DIRECTORY")
        .is_some_and(|value| !value.is_empty());
    if !skips_user_directory {
        directories.push(user_writable_directory());
    }
    let proj_data = env::var_os("PROJ_DATA")
        .or_else(|| env::var_os("PROJ_LIB"))
        .filter(|value| !value.is_empty());
    match proj_data {
        Some(paths) => directories.extend(env::split_paths(&paths)),
        // libproj searches the data directory it was built with when PROJ_DATA is unset, and these are where distributions and source builds install it
        None if cfg!(unix) => {
            directories.extend(["/usr/share/proj", "/usr/local/share/proj"].map(PathBuf::from));
        }
        None => {}
    }
    directories
}

fn has_no_directory(file_name: &str) -> bool {
    let mut components = Path::new(file_name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(_)), None)
    )
}

fn proj_directory_holding(file_name: &str) -> Option<PathBuf> {
    // Path::join returns an absolute file name unchanged, so +nadgrids=/any/file would be opened
    if !SEARCHES_PROJ_DIRECTORIES.load(Ordering::Relaxed) || !has_no_directory(file_name) {
        return None;
    }
    let names = accepted_names(file_name);
    proj_directories()
        .into_iter()
        .find(|directory| names.iter().any(|name| directory.join(name).is_file()))
}

fn loaded_grid(file_name: &str) -> Result<Option<RegisteredGrid>, Error> {
    if let Some(grid) = registered_grid(file_name) {
        return Ok(Some(grid));
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    if let Some(directory) = proj_directory_holding(file_name) {
        register_from_directory(&directory, file_name)?;
    }
    Ok(registered_grid(file_name))
}

fn required_grid(file_name: &str) -> Result<RegisteredGrid, Error> {
    loaded_grid(file_name)?.ok_or_else(|| {
        Error::GridError(format!(
            "grid {file_name} is not registered, register it under any of {}",
            accepted_names(file_name).join(", ")
        ))
    })
}

pub fn is_available(file_name: &str) -> bool {
    // grids.cpp counts a grid available when it finds the file, and reads it only when an operation uses it
    registered_grid(file_name).is_some() || proj_directory_holding(file_name).is_some()
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn register_from_directory(directory: &Path, file_name: &str) -> Result<(), Error> {
    if registered_grid(file_name).is_some() {
        return Ok(());
    }
    let names = accepted_names(file_name);
    let name = names
        .iter()
        .find(|name| directory.join(name).is_file())
        .ok_or_else(|| {
            Error::GridError(format!(
                "none of {} is in {}",
                names.join(", "),
                directory.display()
            ))
        })?;
    match register_file(name, directory.join(name)) {
        // a concurrent call can register the same name between the check above and register_file
        Err(_) if is_registered(name) => {}
        result => result?,
    }
    // defmodel.cpp opens a deformation model's component grids from the same search path as the model
    let component_file_names: Vec<String> = match registered_grid(file_name).map(|grid| grid.file) {
        Some(GridFile::DeformationModel(master)) => {
            master.component_file_names().map(str::to_string).collect()
        }
        _ => Vec::new(),
    };
    for component_file_name in component_file_names {
        register_from_directory(directory, &component_file_name)?;
    }
    Ok(())
}

pub(crate) struct GridListEntry<'a> {
    pub(crate) name: &'a str,
    pub(crate) optional: bool,
}

pub(crate) fn grid_list_entries(list: &str) -> impl Iterator<Item = GridListEntry<'_>> {
    // PROJ string grid lists: names separated by commas, a leading @ marking a grid that may be missing
    list.split(',').map(|entry| match entry.strip_prefix('@') {
        Some(name) => GridListEntry {
            name,
            optional: true,
        },
        None => GridListEntry {
            name: entry,
            optional: false,
        },
    })
}

fn is_grid_list(file_name: &str) -> bool {
    file_name.contains(',') || file_name.starts_with('@') || file_name == NULL_GRID
}

// grids.cpp's implicit "null" grid, a zero shift over the whole world
pub(crate) const NULL_GRID: &str = "null";

fn finite_input(point: GeodeticCoord) -> Result<LambdaPhi, Error> {
    // inv.cpp inv_prepare and gridshift.cpp grid_apply_internal turn HUGE_VAL input into an error
    if !(point.longitude.is_finite() && point.latitude.is_finite()) {
        return Err(Error::ProjectionError(format!(
            "longitude {} latitude {} is not finite",
            point.longitude.to_degrees(),
            point.latitude.to_degrees()
        )));
    }
    Ok(LambdaPhi {
        lambda: point.longitude,
        phi: point.latitude,
    })
}

fn with_height(shifted: LambdaPhi, height: f64) -> GeodeticCoord {
    GeodeticCoord {
        longitude: shifted.lambda,
        latitude: shifted.phi,
        height,
    }
}

struct HorizontalGridShift {
    grids: Arc<HorizontalShiftGridSet>,
}

impl DatumTransformation for HorizontalGridShift {
    fn forward(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        // fwd.cpp fwd_prepare checks and wraps the input of every hgridshift step
        let prepared = prepare_angular_input(point.longitude, point.latitude)?;
        let shifted = self.grids.apply_forward(prepared)?;
        Ok(with_height(shifted, point.height))
    }

    fn inverse(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        let shifted = self.grids.apply_inverse(finite_input(point)?)?;
        Ok(with_height(shifted, point.height))
    }
}

impl DatumTransformation for HorizontalOffsetGrids {
    fn forward(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        let (shifted, height) = self.apply_forward(finite_input(point)?, point.height)?;
        Ok(with_height(shifted, height))
    }

    fn inverse(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        let (shifted, height) = self.apply_inverse(finite_input(point)?, point.height)?;
        Ok(with_height(shifted, height))
    }
}

enum GridListMember<Grids> {
    Null,
    Grids(Arc<Grids>),
}

struct HorizontalGridShiftList {
    members: Vec<GridListMember<HorizontalShiftGridSet>>,
    list: String,
}

impl HorizontalGridShiftList {
    fn member_at(
        &self,
        point: LambdaPhi,
    ) -> Result<&GridListMember<HorizontalShiftGridSet>, Error> {
        // grids.cpp findGrid takes the first grid set holding the point
        self.members
            .iter()
            .find(|member| match member {
                GridListMember::Null => true,
                GridListMember::Grids(grids) => grids.covers(point),
            })
            .ok_or_else(|| Error::Proj {
                code: ProjErrorCode::CoordTransfmOutsideGrid,
                reason: format!(
                    "longitude {} latitude {} is outside every grid of {}",
                    point.lambda.to_degrees(),
                    point.phi.to_degrees(),
                    self.list
                ),
            })
    }
}

impl DatumTransformation for HorizontalGridShiftList {
    fn forward(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        // hgridshift.cpp passes every point through unchanged when +grids opened no grid
        if self.members.is_empty() {
            return Ok(point);
        }
        let prepared = prepare_angular_input(point.longitude, point.latitude)?;
        match self.member_at(prepared)? {
            GridListMember::Null => Ok(point),
            GridListMember::Grids(grids) => {
                Ok(with_height(grids.apply_forward(prepared)?, point.height))
            }
        }
    }

    fn inverse(&self, point: GeodeticCoord, _epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        if self.members.is_empty() {
            return Ok(point);
        }
        let input = finite_input(point)?;
        match self.member_at(input)? {
            GridListMember::Null => Ok(point),
            GridListMember::Grids(grids) => {
                Ok(with_height(grids.apply_inverse(input)?, point.height))
            }
        }
    }
}

fn opened_list_member<Grids>(
    entry: &GridListEntry,
    open: fn(&GridFile, &str) -> Result<Grids, String>,
    served: &str,
) -> Result<Option<Grids>, Error> {
    // grids.cpp getListOfGridSets, pj_vgrid_init and pj_generic_grid_init leave out a grid marked optional that is missing or that they cannot open, and any other such grid fails the list
    let grid = if entry.optional {
        let Some(grid) = loaded_grid(entry.name).ok().flatten() else {
            return Ok(None);
        };
        grid
    } else {
        required_grid(entry.name)?
    };
    match open(&grid.file, &grid.name) {
        Ok(grids) => Ok(Some(grids)),
        Err(_) if entry.optional => Ok(None),
        Err(reason) => Err(Error::GridError(format!(
            "grid {} cannot serve {served}: {reason}",
            grid.name
        ))),
    }
}

fn grid_list<Grids>(
    list: &str,
    open: fn(&GridFile, &str) -> Result<Arc<Grids>, String>,
) -> Result<Vec<GridListMember<Grids>>, Error> {
    let mut members = Vec::new();
    for entry in grid_list_entries(list) {
        if entry.name == NULL_GRID {
            members.push(GridListMember::Null);
            continue;
        }
        if let Some(grids) = opened_list_member(&entry, open, list)? {
            members.push(GridListMember::Grids(grids));
        }
    }
    Ok(members)
}

fn horizontal_grid_shift_list(
    list: &str,
) -> Result<Box<dyn DatumTransformation + Send + Sync>, Error> {
    Ok(Box::new(HorizontalGridShiftList {
        members: grid_list(list, GridFile::horizontal_shift_grids)?,
        list: list.to_string(),
    }))
}

struct ReversedFile(Box<dyn DatumTransformation + Send + Sync>);

impl DatumTransformation for ReversedFile {
    fn forward(&self, point: GeodeticCoord, epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        self.0.inverse(point, epoch)
    }

    fn inverse(&self, point: GeodeticCoord, epoch: Option<f64>) -> Result<GeodeticCoord, Error> {
        self.0.forward(point, epoch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterpolationCrs {
    Source,
    Target,
}

#[derive(Clone, Copy)]
enum GridMethod {
    // singleoperation.cpp exports these three as hgridshift, gridshift and xyzgridshift steps
    HorizontalShift,
    HorizontalOffset,
    GeocentricTranslation,
}

const LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE: u32 = 8656;
const LATITUDE_DIFFERENCE_FILE: u32 = 8657;
const GEOCENTRIC_TRANSLATION_FILE: u32 = 8727;

// proj.db's NADCON and NADCON5 alternatives are keyed by the latitude file
const GRID_METHODS: [(u32, GridMethod, u32); 5] = [
    (9613, GridMethod::HorizontalShift, LATITUDE_DIFFERENCE_FILE),
    (
        9614,
        GridMethod::HorizontalShift,
        LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
    ),
    (
        9615,
        GridMethod::HorizontalShift,
        LATITUDE_AND_LONGITUDE_DIFFERENCE_FILE,
    ),
    (1074, GridMethod::HorizontalOffset, LATITUDE_DIFFERENCE_FILE),
    (
        1087,
        GridMethod::GeocentricTranslation,
        GEOCENTRIC_TRANSLATION_FILE,
    ),
];

fn method_and_grid_file<'a>(
    method_code: u32,
    grid_files: &[(u32, &'a str)],
) -> Result<(GridMethod, &'a str), Error> {
    let (_, method, parameter_code) = GRID_METHODS
        .iter()
        .find(|(code, _, _)| *code == method_code)
        .ok_or_else(|| {
            Error::ProjectionError(format!(
                "EPSG method {method_code} is not a horizontal grid method"
            ))
        })?;
    let file_name = grid_files
        .iter()
        .find(|(code, _)| code == parameter_code)
        .map(|(_, file_name)| *file_name)
        .ok_or_else(|| {
            Error::ProjectionError(format!(
                "EPSG method {method_code}: missing parameter {parameter_code}"
            ))
        })?;
    Ok((*method, file_name))
}

pub fn grid_transformation_from_epsg_method(
    method_code: u32,
    grid_files: &[(u32, &str)],
    source_ellipsoid: &Ellipsoid,
    target_ellipsoid: &Ellipsoid,
    interpolation_crs: Option<InterpolationCrs>,
) -> Result<Box<dyn DatumTransformation + Send + Sync>, Error> {
    let (method, file_name) = method_and_grid_file(method_code, grid_files)?;
    if matches!(method, GridMethod::HorizontalShift) && is_grid_list(file_name) {
        return horizontal_grid_shift_list(file_name);
    }
    let grid = required_grid(file_name)?;
    let unusable = |reason: String| {
        Error::GridError(format!(
            "grid {} cannot serve EPSG method {method_code}: {reason}",
            grid.name
        ))
    };
    let transformation: Box<dyn DatumTransformation + Send + Sync> = match method {
        GridMethod::HorizontalShift => Box::new(HorizontalGridShift {
            grids: grid
                .file
                .horizontal_shift_grids(&grid.name)
                .map_err(unusable)?,
        }),
        GridMethod::HorizontalOffset => {
            let grids = grid
                .file
                .generic_shift_grids(&grid.name)
                .map_err(unusable)?;
            // substitutePROJAlternativeGridNames turns NADCON5 into a gridshift step whose height band applies
            Box::new(
                HorizontalOffsetGrids::new(vec![grids], HeightOffset::Applied, None)
                    .map_err(unusable)?,
            )
        }
        GridMethod::GeocentricTranslation => {
            // singleoperation.cpp substitutes no reversed file for this method
            if grid.file_applies_in_reverse {
                return Err(unusable(format!(
                    "Inverse direction for {file_name} not supported"
                )));
            }
            // singleoperation.cpp places the grid in the interpolation CRS, which must be the source or the target CRS
            let interpolation_crs = interpolation_crs.ok_or_else(|| {
                Error::ProjectionError(format!(
                    "EPSG method {method_code} needs an interpolation CRS, the source or the target CRS"
                ))
            })?;
            let grids = translation_grid_set(&grid.file, &grid.name).map_err(unusable)?;
            Box::new(GeocentricTranslationGrids::new(
                ThreeBandGridList::single(grids),
                source_ellipsoid,
                target_ellipsoid,
                interpolation_crs,
                1.0,
            )?)
        }
    };
    if grid.file_applies_in_reverse {
        return Ok(Box::new(ReversedFile(transformation)));
    }
    Ok(transformation)
}

pub fn general_shift_grid_transformation(
    file_name: &str,
    height_offset: HeightOffset,
) -> Result<Box<dyn DatumTransformation + Send + Sync>, Error> {
    // singleoperation.cpp runs PROJ's GENERAL_SHIFT_GTIFF method as a gridshift step
    let grid = required_grid(file_name)?;
    let unusable = |reason: String| {
        Error::GridError(format!(
            "grid {} cannot serve GENERAL_SHIFT_GTIFF: {reason}",
            grid.name
        ))
    };
    let grids = grid
        .file
        .generic_shift_grids(&grid.name)
        .map_err(unusable)?;
    let transformation: Box<dyn DatumTransformation + Send + Sync> =
        Box::new(HorizontalOffsetGrids::new(vec![grids], height_offset, None).map_err(unusable)?);
    if grid.file_applies_in_reverse {
        return Ok(Box::new(ReversedFile(transformation)));
    }
    Ok(transformation)
}

pub(crate) struct ProjGridShift {
    pub(crate) transformation: Box<dyn DatumTransformation + Send + Sync>,
    pub(crate) is_projected: bool,
}

pub(crate) fn proj_grid_shift(
    list: &str,
    height_offset: HeightOffset,
    interpolation: Option<GridInterpolation>,
) -> Result<ProjGridShift, Error> {
    // gridshift.cpp opens +grids through grids.cpp pj_generic_grid_init, by the names filemanager.cpp looks up, never reversed
    let mut grid_sets = Vec::new();
    for entry in grid_list_entries(list) {
        // grids.cpp GenericShiftGridSet::open gives "null" a grid without TYPE, which gridshift.cpp checkGridTypes refuses
        if entry.name == NULL_GRID {
            return Err(Error::GridError(format!(
                "grids {list} cannot serve gridshift: Missing TYPE metadata item in grid(s)."
            )));
        }
        if let Some(grids) = opened_list_member(&entry, GridFile::generic_shift_grids, "gridshift")?
        {
            grid_sets.push(grids);
        }
    }
    let grids =
        HorizontalOffsetGrids::new(grid_sets, height_offset, interpolation).map_err(|reason| {
            Error::GridError(format!("grids {list} cannot serve gridshift: {reason}"))
        })?;
    Ok(ProjGridShift {
        is_projected: grids.is_projected(),
        transformation: Box::new(grids),
    })
}

pub(crate) struct RegisteredTinShift {
    pub(crate) tin: Arc<TinShift>,
    pub(crate) file_applies_in_reverse: bool,
}

pub(crate) fn tin_shift(file_name: &str) -> Result<RegisteredTinShift, Error> {
    let grid = required_grid(file_name)?;
    match &grid.file {
        GridFile::Tin(tin) => Ok(RegisteredTinShift {
            tin: Arc::clone(tin),
            file_applies_in_reverse: grid.file_applies_in_reverse,
        }),
        GridFile::Ntv1Ntv2Ctable2(_)
        | GridFile::GeoTiff(_)
        | GridFile::Gtx(_)
        | GridFile::DeformationModel(_) => Err(Error::GridError(format!(
            "grid {} cannot serve tinshift: it is not a triangulation",
            grid.name
        ))),
    }
}

fn usable_in_its_own_direction(grid: RegisteredGrid, user: &str) -> Result<RegisteredGrid, Error> {
    // singleoperation.cpp substitutes no reversed file for the velocity grid and deformation model methods
    if grid.file_applies_in_reverse {
        return Err(Error::GridError(format!(
            "grid {} cannot serve {user}: Inverse direction for {} not supported",
            grid.name, grid.name
        )));
    }
    Ok(grid)
}

pub(crate) fn velocity_grid_shift(
    file_name: &str,
    ellipsoid: &Ellipsoid,
    time: DeformationTime,
) -> Result<VelocityGridShift, Error> {
    // singleoperation.cpp writes the velocity grid methods as a deformation step with +grids
    let grid = usable_in_its_own_direction(required_grid(file_name)?, "deformation")?;
    let grids = velocity_grid_set(&grid.file, &grid.name).map_err(|reason| {
        Error::GridError(format!(
            "grid {} cannot serve deformation: {reason}",
            grid.name
        ))
    })?;
    VelocityGridShift::new(VelocityGrids::east_north_up(grids), ellipsoid, time)
}

pub(crate) fn geocentric_translation_grid(
    file_name: &str,
) -> Result<GeocentricTranslationGrids, Error> {
    let grid = usable_in_its_own_direction(required_grid(file_name)?, "xyzgridshift")?;
    let grids = translation_grid_set(&grid.file, &grid.name).map_err(|reason| {
        Error::GridError(format!(
            "grid {} cannot serve xyzgridshift: {reason}",
            grid.name
        ))
    })?;
    // singleoperation.cpp writes this xyzgridshift step with no ellipsoid, grid_ref or multiplier, which leaves pj_init's GRS80, the input CRS and 1
    GeocentricTranslationGrids::new(
        ThreeBandGridList::single(grids),
        &Ellipsoid::GRS80,
        &Ellipsoid::GRS80,
        InterpolationCrs::Source,
        1.0,
    )
}

pub(crate) fn proj_geocentric_translation_grid(
    list: &str,
    ellipsoid: &Ellipsoid,
    grid_reference: InterpolationCrs,
    multiplier: f64,
) -> Result<GeocentricTranslationGrids, Error> {
    // xyzgridshift.cpp opens +grids with pj_generic_grid_init, and its cart step, on the step's ellipsoid, places the point in the grid
    GeocentricTranslationGrids::new(
        ThreeBandGridList::opened(list, translation_grid_set)?,
        ellipsoid,
        ellipsoid,
        grid_reference,
        multiplier,
    )
}

pub(crate) fn deformation_model(
    file_name: &str,
    ellipsoid: &Ellipsoid,
) -> Result<DeformationModel, Error> {
    let grid = usable_in_its_own_direction(required_grid(file_name)?, "defmodel")?;
    match &grid.file {
        GridFile::DeformationModel(master) => {
            DeformationModel::new(&grid.name, Arc::clone(master), ellipsoid)
        }
        GridFile::Ntv1Ntv2Ctable2(_)
        | GridFile::GeoTiff(_)
        | GridFile::Gtx(_)
        | GridFile::Tin(_) => Err(Error::GridError(format!(
            "grid {} cannot serve defmodel: it is not a deformation model master file",
            grid.name
        ))),
    }
}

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

pub(crate) fn interpolation_crs_side(
    interpolation: &Crs,
    source: &Crs,
    target: &Crs,
) -> Result<InterpolationCrs, Error> {
    // singleoperation.cpp tries the target CRS first, ignoring axis order
    let same = |crs: &Crs| {
        interpolation.is_equivalent_to(crs, Criterion::EquivalentExceptAxisOrderGeogcrs)
    };
    if same(target) {
        return Ok(InterpolationCrs::Target);
    }
    if same(source) {
        return Ok(InterpolationCrs::Source);
    }
    Err(Error::ProjectionError(format!(
        "interpolation CRS {} is neither the source nor the target CRS",
        interpolation.name()
    )))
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
