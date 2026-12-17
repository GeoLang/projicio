// adapted from PROJ src/grids.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::{Arc, OnceLock};

use geotiff_reader::{
    GT_MODEL_TYPE_KEY, GT_RASTER_TYPE_KEY, GeoTiffDirectories, GeoTiffDirectory,
    MODEL_TYPE_GEOGRAPHIC, MODEL_TYPE_PROJECTED, RASTER_PIXEL_IS_AREA, RangeRead, SampleFormat,
    check_nodata,
};

use super::grid::{Extent, HorizontalShiftGrid, HorizontalShiftGridSet, ShiftNodes};
use super::reader::{ARC_SECOND_TO_RADIAN, checked_extent};
use super::vertical::{VerticalShiftGrid, VerticalShiftGridSet, VerticalShiftValues};
use crate::Error;
use crate::projection::epsg_method::LambdaPhi;

struct GeoTiffBytes(Vec<u8>);

impl RangeRead for GeoTiffBytes {
    fn read_range(&self, offset: u64, len: u64) -> Result<Vec<u8>, geotiff_reader::Error> {
        self.0.as_slice().read_range(offset, len)
    }
}

struct GeoTiffFile {
    name: String,
    directories: GeoTiffDirectories<GeoTiffBytes>,
}

pub(super) struct GeoTiffRaster {
    file: Arc<GeoTiffFile>,
    ifd: usize,
    // grids.cpp GTiffGrid::readValue's values of each block, one Vec per band, in tiff row order
    blocks: Vec<OnceLock<Vec<Vec<f32>>>>,
    pub width: usize,
    pub height: usize,
    pub extent: Extent,
    // geotiff georeferencing with a negative vertical resolution stores the south row first
    south_row_first: bool,
    // grids.cpp GTiffGrid's m_adfScale and m_adfOffset, empty when no band has either
    scales: Vec<ScaleAndOffset>,
    nodata: Option<f32>,
}

impl GeoTiffRaster {
    fn directory(&self) -> &GeoTiffDirectory {
        &self.file.directories.directories()[self.ifd]
    }

    pub fn band_count(&self) -> usize {
        self.directory().layout.samples
    }

    fn tiff_row(&self, row: usize) -> usize {
        if self.south_row_first {
            row
        } else {
            self.height - 1 - row
        }
    }

    pub fn block_reader(&self) -> BlockReader<'_> {
        BlockReader {
            raster: self,
            last_block: None,
        }
    }

    fn block(&self, block_column: usize, block_row: usize) -> Result<&[Vec<f32>], Error> {
        let layout = &self.directory().layout;
        let block = block_row * layout.width.div_ceil(layout.tile_width) + block_column;
        let slot = &self.blocks[block];
        if let Some(values) = slot.get() {
            return Ok(values);
        }
        let values = self.read_block(block, block_column, block_row)?;
        Ok(slot.get_or_init(|| values))
    }

    fn read_block(
        &self,
        block: usize,
        block_column: usize,
        block_row: usize,
    ) -> Result<Vec<Vec<f32>>, Error> {
        let layout = &self.directory().layout;
        let stored_bands = self
            .file
            .directories
            .read_window_typed(
                self.ifd,
                block_column * layout.tile_width,
                block_row * layout.tile_height,
                layout.tile_width,
                layout.tile_height,
            )
            .map_err(|error| {
                Error::GridError(format!(
                    "could not read block {} of GeoTIFF IFD {} of grid {}: {error}",
                    block, self.ifd, self.file.name
                ))
            })?;
        let values: Vec<Vec<f32>> = stored_bands
            .iter()
            .enumerate()
            .map(|(band, stored)| {
                let scale = self.scales.get(band).copied();
                stored
                    .widened()
                    .expect("GeoTiffDirectories opens only samples that fit an f64")
                    .into_iter()
                    .map(|value| match scale {
                        // grids.cpp GTiffGrid::readValue leaves nodata unscaled
                        Some(scale) if self.nodata != Some(value as f32) => {
                            (value * scale.scale + scale.offset) as f32
                        }
                        _ => value as f32,
                    })
                    .collect()
            })
            .collect();
        Ok(values)
    }

    pub fn is_nodata(&self, value: f32) -> bool {
        // grids.cpp GTiffGrid::isNodata
        self.nodata == Some(value) || value.is_nan()
    }

    pub fn skips_nodata_test(
        &self,
        first_column: usize,
        first_row: usize,
        window: usize,
        requested_bands: &[usize],
    ) -> bool {
        // grids.cpp GTiffGrid::valuesAt skips the nodata test for one to three consecutive bands of a window inside one 256 by 256 float32 block of a grid with no nodata and no scale
        let directory = self.directory();
        let layout = &directory.layout;
        let last_column = first_column + window - 1;
        let last_row = first_row + window - 1;
        layout.tile_width == 256
            && layout.tile_height == 256
            && layout.samples > 1
            && directory.planar_configuration == PLANAR_CONFIGURATION_CONTIGUOUS
            && layout.sample_format() == SampleFormat::F32
            && self.nodata.is_none()
            && self.scales.is_empty()
            && first_column / 256 == last_column / 256
            && self.tiff_row(first_row) / 256 == self.tiff_row(last_row) / 256
            && (1..=3).contains(&requested_bands.len())
            && requested_bands
                .windows(2)
                .all(|pair| pair[1] == pair[0] + 1)
    }

    pub fn metadata_item(&self, name: &str, band: Option<usize>) -> Option<&str> {
        self.directory()
            .gdal_metadata_item(name, band.map(|band| band as u32))
    }
}

#[derive(Clone, Copy)]
struct TiffBlock<'raster> {
    first_column: usize,
    first_tiff_row: usize,
    values: &'raster [Vec<f32>],
}

pub(super) struct BlockReader<'raster> {
    raster: &'raster GeoTiffRaster,
    last_block: Option<TiffBlock<'raster>>,
}

impl<'raster> BlockReader<'raster> {
    fn block_containing(
        &self,
        column: usize,
        tiff_row: usize,
    ) -> Result<TiffBlock<'raster>, Error> {
        let raster = self.raster;
        let layout = &raster.directory().layout;
        let block_column = column / layout.tile_width;
        let block_row = tiff_row / layout.tile_height;
        Ok(TiffBlock {
            first_column: block_column * layout.tile_width,
            first_tiff_row: block_row * layout.tile_height,
            values: raster.block(block_column, block_row)?,
        })
    }

    pub fn values<const N: usize>(
        &mut self,
        bands: [usize; N],
        column: usize,
        row: usize,
    ) -> Result<[f32; N], Error> {
        // grids.cpp GTiffGrid::valueAt, with row 0 at the south edge and column 0 at the west edge
        let layout = &self.raster.directory().layout;
        let tiff_row = self.raster.tiff_row(row);
        let contains = |block: &TiffBlock| {
            (block.first_column..block.first_column + layout.tile_width).contains(&column)
                && (block.first_tiff_row..block.first_tiff_row + layout.tile_height)
                    .contains(&tiff_row)
        };
        let block = match self.last_block {
            Some(block) if contains(&block) => block,
            _ => {
                let block = self.block_containing(column, tiff_row)?;
                self.last_block = Some(block);
                block
            }
        };
        let offset =
            (tiff_row - block.first_tiff_row) * layout.tile_width + (column - block.first_column);
        Ok(bands.map(|band| block.values[band][offset]))
    }
}

// tiff NewSubfileType value for a page of a multi-page file
const FILETYPE_PAGE: u32 = 2;
const PHOTOMETRIC_MIN_IS_BLACK: u16 = 1;
const PLANAR_CONFIGURATION_CONTIGUOUS: u16 = 1;
// grids.cpp GTiffDataset::nextGrid reads 16 and 32 bit integers and 32 and 64 bit floats
const READABLE_SAMPLE_FORMATS: [SampleFormat; 6] = [
    SampleFormat::I16,
    SampleFormat::U16,
    SampleFormat::I32,
    SampleFormat::U32,
    SampleFormat::F32,
    SampleFormat::F64,
];

struct RasterGeometry {
    extent: Extent,
    south_row_first: bool,
}

enum IfdRefusal {
    // grids.cpp GTiffDataset::nextGrid returns no grid
    Unreadable(String),
}

fn raster_geometry(directory: &GeoTiffDirectory) -> Result<RasterGeometry, IfdRefusal> {
    // grids.cpp GTiffDataset::nextGrid
    let unreadable = |reason: &str| IfdRefusal::Unreadable(reason.to_string());
    let layout = &directory.layout;
    let sample_format = layout.sample_format();
    if !READABLE_SAMPLE_FORMATS.contains(&sample_format) {
        return Err(IfdRefusal::Unreadable(format!(
            "Unsupported combination of SampleFormat and BitsPerSample values: {}",
            sample_format.name()
        )));
    }
    if directory
        .photometric_interpretation
        .is_some_and(|photometric| photometric != PHOTOMETRIC_MIN_IS_BLACK)
    {
        return Err(unreadable("Unsupported Photometric value"));
    }
    let is_geographic = match directory.geo_keys.short(GT_MODEL_TYPE_KEY) {
        None | Some(MODEL_TYPE_GEOGRAPHIC) => true,
        Some(MODEL_TYPE_PROJECTED) => false,
        Some(_) => {
            return Err(unreadable(
                "Only GTModelTypeGeoKey = ModelTypeGeographic or ModelTypeProjected are supported",
            ));
        }
    };
    let pixel_is_area = directory.geo_keys.short(GT_RASTER_TYPE_KEY) == Some(RASTER_PIXEL_IS_AREA);

    let (mut west, mut north, horizontal_resolution, vertical_resolution) =
        match directory.model_transformation {
            Some(matrix) => {
                if matrix[1] != 0.0 || matrix[4] != 0.0 {
                    return Err(unreadable(
                        "Rotational terms not supported in GeoTransformationMatrix tag",
                    ));
                }
                (matrix[3], matrix[7], matrix[0], -matrix[5])
            }
            None => {
                let scale = directory
                    .model_pixel_scale
                    .ok_or_else(|| unreadable("No GeoPixelScale tag"))?;
                let [tiepoint] = directory.model_tiepoints.as_slice() else {
                    return Err(IfdRefusal::Unreadable(format!(
                        "Wrong number of values in GeoTiePoints tag: {} tiepoints",
                        directory.model_tiepoints.len()
                    )));
                };
                (
                    tiepoint[3] - tiepoint[0] * scale[0],
                    tiepoint[4] + tiepoint[1] * scale[1],
                    scale[0],
                    scale[1],
                )
            }
        };
    if pixel_is_area {
        west += 0.5 * horizontal_resolution;
        north -= 0.5 * vertical_resolution;
    }
    let in_extent_units = |value: f64| {
        if is_geographic {
            value.to_radians()
        } else {
            value
        }
    };
    let mut extent = Extent {
        west: in_extent_units(west),
        north: in_extent_units(north),
        resolution_x: in_extent_units(horizontal_resolution),
        resolution_y: in_extent_units(vertical_resolution.abs()),
        east: in_extent_units(west + horizontal_resolution * (layout.width - 1) as f64),
        south: in_extent_units(north - vertical_resolution * (layout.height - 1) as f64),
        is_geographic,
    };
    if vertical_resolution < 0.0 {
        std::mem::swap(&mut extent.north, &mut extent.south);
    }
    Ok(RasterGeometry {
        extent: checked_extent(extent).map_err(IfdRefusal::Unreadable)?,
        south_row_first: vertical_resolution < 0.0,
    })
}

#[derive(Clone, Copy)]
struct ScaleAndOffset {
    scale: f64,
    offset: f64,
}

fn band_scales(directory: &GeoTiffDirectory) -> Result<Vec<ScaleAndOffset>, String> {
    // grids.cpp GTiffGrid's constructor gives every band a scale and offset once one band has either
    let band_count = directory.layout.samples;
    let mut scales = Vec::new();
    for item in &directory.gdal_metadata {
        let role = item.role.as_deref();
        if role != Some("offset") && role != Some("scale") {
            continue;
        }
        let Some(band) = item.sample.map(|sample| sample as usize) else {
            continue;
        };
        if band >= band_count {
            continue;
        }
        let value: f64 = item.value.trim().parse().map_err(|_| {
            format!(
                "GDAL_METADATA {} of band {band} is {:?}, not a number",
                item.name, item.value
            )
        })?;
        if scales.is_empty() {
            scales = vec![
                ScaleAndOffset {
                    scale: 1.0,
                    offset: 0.0
                };
                band_count
            ];
        }
        if role == Some("offset") {
            scales[band].offset = value;
        } else {
            scales[band].scale = value;
        }
    }
    Ok(scales)
}

pub(super) fn read_geotiff_rasters(
    name: &str,
    bytes: &[u8],
) -> Result<Vec<Arc<GeoTiffRaster>>, String> {
    // grids.cpp GTiffDataset::nextGrid logs the first IFD it or libtiff refuses and keeps the grids before it
    let directories = GeoTiffDirectories::open_before_refusal(GeoTiffBytes(bytes.to_vec()))
        .map_err(|error| format!("it is not a readable GeoTIFF: {error}"))?
        .readable;
    let file = Arc::new(GeoTiffFile {
        name: name.to_string(),
        directories,
    });
    let mut rasters = Vec::new();
    for (ifd, directory) in file.directories.directories().iter().enumerate() {
        let in_ifd = |reason: String| format!("GeoTIFF IFD {ifd}: {reason}");
        let geometry = match raster_geometry(directory) {
            Ok(geometry) => geometry,
            Err(IfdRefusal::Unreadable(reason)) if ifd == 0 => return Err(in_ifd(reason)),
            // GTiffHGridShiftSet::open, GTiffVGridShiftSet::open and GTiffGenericGridShiftSet::open stop at the first IFD nextGrid cannot read and use the grids before it
            Err(IfdRefusal::Unreadable(_)) => break,
        };
        // GTiffHGridShiftSet::open, GTiffVGridShiftSet::open and GTiffGenericGridShiftSet::open throw for a first IFD of any other NewSubfileType and skip later ones
        if !matches!(directory.new_subfile_type, 0 | FILETYPE_PAGE) {
            if ifd == 0 {
                return Err(in_ifd(format!(
                    "Invalid subfileType {}",
                    directory.new_subfile_type
                )));
            }
            continue;
        }
        let layout = &directory.layout;
        // geotiff-reader refuses to read an integer band whose GDAL_NODATA its type cannot hold
        check_nodata(layout.sample_format(), layout.nodata())
            .map_err(|error| in_ifd(error.to_string()))?;
        let block_count =
            layout.width.div_ceil(layout.tile_width) * layout.height.div_ceil(layout.tile_height);
        rasters.push(Arc::new(GeoTiffRaster {
            file: Arc::clone(&file),
            ifd,
            blocks: (0..block_count).map(|_| OnceLock::new()).collect(),
            width: layout.width,
            height: layout.height,
            extent: geometry.extent,
            south_row_first: geometry.south_row_first,
            scales: band_scales(directory).map_err(in_ifd)?,
            nodata: layout
                .nodata()
                .and_then(geotiff_reader::Nodata::f64)
                .map(|nodata| nodata as f32),
        }));
    }
    Ok(rasters)
}

struct TreeEntry<'a> {
    extent: Extent,
    grid_name: Option<&'a str>,
    parent_grid_name: Option<&'a str>,
    grid_type: Option<&'a str>,
}

struct GridTree {
    top_level_indices: Vec<usize>,
    child_indices: Vec<Vec<usize>>,
}

fn grid_tree(entries: &[TreeEntry<'_>]) -> GridTree {
    // grids.cpp insertIntoHierarchy and the insertGrid of GTiffHGrid, GTiffVGrid and GTiffGenericGrid
    let mut top_level_indices = Vec::new();
    let mut child_indices = vec![Vec::new(); entries.len()];
    let mut index_by_name: HashMap<&str, usize> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if let Some(name) = entry.grid_name {
            index_by_name.insert(name, index);
        }
        match entry.parent_grid_name {
            Some(parent_name) => {
                let named_parent = index_by_name
                    .get(parent_name)
                    .copied()
                    .filter(|&parent| entries[parent].extent.encloses(&entry.extent));
                if let Some(parent) = named_parent {
                    child_indices[parent].push(index);
                    continue;
                }
            }
            None if entry.grid_name.is_some() => {
                top_level_indices.push(index);
                continue;
            }
            None => {}
        }
        let top_level_parent = top_level_indices.iter().copied().find(|&candidate| {
            let same_type = entry
                .grid_type
                .is_none_or(|grid_type| entries[candidate].grid_type == Some(grid_type));
            same_type && entries[candidate].extent.encloses(&entry.extent)
        });
        let Some(mut parent) = top_level_parent else {
            top_level_indices.push(index);
            continue;
        };
        while let Some(child) = child_indices[parent]
            .iter()
            .copied()
            .find(|&child| entries[child].extent.encloses(&entry.extent))
        {
            parent = child;
        }
        child_indices[parent].push(index);
    }
    GridTree {
        top_level_indices,
        child_indices,
    }
}

pub(super) struct GeoTiffShiftBands {
    raster: Arc<GeoTiffRaster>,
    latitude_band: usize,
    longitude_band: usize,
    radians_per_unit: f64,
    positive_east: bool,
}

impl GeoTiffShiftBands {
    pub fn shifts_at(&self, nodes: [(usize, usize); 4]) -> Result<[[f32; 2]; 4], Error> {
        let mut reader = self.raster.block_reader();
        let mut shifts = [[0.0; 2]; 4];
        for (shift, (column, row)) in shifts.iter_mut().zip(nodes) {
            // grids.cpp GTiffHGrid::valueAt
            let [longitude, latitude] = reader
                .values([self.longitude_band, self.latitude_band], column, row)?
                .map(|value| (f64::from(value) * self.radians_per_unit) as f32);
            let east_longitude = if self.positive_east {
                longitude
            } else {
                -longitude
            };
            *shift = [east_longitude, latitude];
        }
        Ok(shifts)
    }
}

fn refuse_projected(raster: &GeoTiffRaster) -> Result<(), String> {
    // grids.cpp pj_hgrid_apply and pj_vgrid_value refuse a grid in projected coordinates
    if raster.extent.is_geographic {
        return Ok(());
    }
    Err("Can only handle grids referenced in a geographic CRS".into())
}

pub(super) fn horizontal_shift_grids(
    name: &str,
    rasters: &[Arc<GeoTiffRaster>],
) -> Result<HorizontalShiftGridSet, String> {
    // grids.cpp GTiffHGridShiftSet::open, whose band choice, unit and sign carry over from one IFD to the next
    let mut latitude_band = 0;
    let mut longitude_band = 1;
    let mut radians_per_unit = ARC_SECOND_TO_RADIAN;
    let mut positive_east = true;
    let mut grids = Vec::new();
    let mut entries = Vec::new();
    for (position, raster) in rasters.iter().enumerate() {
        refuse_projected(raster)?;
        let first = position == 0;
        let band_count = raster.band_count();
        if band_count < 2 {
            if first {
                return Err("At least 2 samples per pixel needed".into());
            }
            continue;
        }
        let mut described = false;
        let mut found_latitude = false;
        let mut found_longitude = false;
        for band in 0..band_count {
            let description = raster.metadata_item("DESCRIPTION", Some(band));
            described |= description.is_some();
            if description == Some("latitude_offset") {
                latitude_band = band;
                found_latitude = true;
            } else if description == Some("longitude_offset") {
                longitude_band = band;
                found_longitude = true;
            }
        }
        if described && !found_latitude && !found_longitude {
            if first {
                return Err(
                    "IFD 0 has channel descriptions, but no longitude_offset/latitude_offset channel"
                        .into(),
                );
            }
            continue;
        }
        if found_latitude && !found_longitude {
            return Err("Found latitude_offset channel, but not longitude_offset".into());
        }
        if found_longitude && !found_latitude {
            return Err("Found longitude_offset channel, but not latitude_offset".into());
        }
        if latitude_band >= band_count || longitude_band >= band_count {
            return Err("Invalid sample index".into());
        }
        if found_longitude {
            match raster.metadata_item("positive_value", Some(longitude_band)) {
                Some("west") => positive_east = false,
                Some("east") => positive_east = true,
                Some(other) => {
                    return Err(format!("Unsupported value {other} for 'positive_value'"));
                }
                None => {}
            }
        }
        let latitude_unit = raster.metadata_item("UNITTYPE", Some(latitude_band));
        if latitude_unit != raster.metadata_item("UNITTYPE", Some(longitude_band)) {
            return Err("Different unit for longitude and latitude offset".into());
        }
        if let Some(unit) = latitude_unit {
            radians_per_unit = match unit {
                "arc-second" | "arc-seconds per year" => ARC_SECOND_TO_RADIAN,
                "radian" => 1.0,
                "degree" => PI / 180.0,
                other => return Err(format!("Unsupported unit {other}")),
            };
        }
        entries.push(TreeEntry {
            extent: raster.extent,
            grid_name: raster.metadata_item("grid_name", None),
            parent_grid_name: raster.metadata_item("parent_grid_name", None),
            grid_type: raster.metadata_item("TYPE", None),
        });
        grids.push(HorizontalShiftGrid {
            width: raster.width,
            height: raster.height,
            extent: raster.extent,
            nodes: ShiftNodes::GeoTiff(GeoTiffShiftBands {
                raster: Arc::clone(raster),
                latitude_band,
                longitude_band,
                radians_per_unit,
                positive_east,
            }),
            child_indices: Vec::new(),
        });
    }
    let tree = grid_tree(&entries);
    for (grid, children) in grids.iter_mut().zip(tree.child_indices) {
        grid.child_indices = children;
    }
    Ok(HorizontalShiftGridSet {
        name: name.to_string(),
        grids,
        top_level_indices: tree.top_level_indices,
    })
}

pub(super) fn vertical_shift_grids(
    name: &str,
    rasters: &[Arc<GeoTiffRaster>],
) -> Result<VerticalShiftGridSet, String> {
    // grids.cpp GTiffVGridShiftSet::open, whose band choice carries over from one IFD to the next
    let mut band = 0;
    let mut grids = Vec::new();
    let mut entries = Vec::new();
    for (position, raster) in rasters.iter().enumerate() {
        refuse_projected(raster)?;
        let first = position == 0;
        let mut described = false;
        let mut found_shift = false;
        for candidate in 0..raster.band_count() {
            let description = raster.metadata_item("DESCRIPTION", Some(candidate));
            described |= description.is_some();
            if matches!(
                description,
                Some(
                    "geoid_undulation"
                        | "vertical_offset"
                        | "hydroid_height"
                        | "ellipsoidal_height_offset"
                )
            ) {
                band = candidate;
                found_shift = true;
            }
        }
        if described && !found_shift {
            if first {
                return Err(
                    "IFD 0 has channel descriptions, but no geoid_undulation/vertical_offset/hydroid_height/ellipsoidal_height_offset channel"
                        .into(),
                );
            }
            continue;
        }
        if band >= raster.band_count() {
            return Err("Invalid sample index".into());
        }
        entries.push(TreeEntry {
            extent: raster.extent,
            grid_name: raster.metadata_item("grid_name", None),
            parent_grid_name: raster.metadata_item("parent_grid_name", None),
            grid_type: raster.metadata_item("TYPE", None),
        });
        grids.push(VerticalShiftGrid {
            width: raster.width,
            height: raster.height,
            extent: raster.extent,
            values: VerticalShiftValues::GeoTiff {
                raster: Arc::clone(raster),
                band,
            },
            child_indices: Vec::new(),
        });
    }
    let tree = grid_tree(&entries);
    for (grid, children) in grids.iter_mut().zip(tree.child_indices) {
        grid.child_indices = children;
    }
    Ok(VerticalShiftGridSet {
        name: name.to_string(),
        grids,
        top_level_indices: tree.top_level_indices,
    })
}

pub(super) struct GenericShiftGrid {
    pub raster: Arc<GeoTiffRaster>,
    // grids.cpp GTiffGenericGrid reads an item it lacks from the file's first grid when it has no TYPE of its own
    first_grid: Option<Arc<GeoTiffRaster>>,
    grid_type: Option<String>,
    child_indices: Vec<usize>,
}

impl GenericShiftGrid {
    pub fn metadata_item(&self, name: &str, band: Option<usize>) -> Option<&str> {
        self.raster
            .metadata_item(name, band)
            .or_else(|| self.first_grid.as_ref()?.metadata_item(name, band))
    }
}

pub(super) struct GenericShiftGridSet {
    pub name: String,
    pub grids: Vec<GenericShiftGrid>,
    top_level_indices: Vec<usize>,
}

impl GenericShiftGridSet {
    pub fn top_level_subtrees(&self) -> Vec<Vec<usize>> {
        // grids.cpp GenericShiftGridSet::gridAt matches the TYPE of a top level grid and then searches its subgrids
        self.top_level_indices
            .iter()
            .map(|&top_level_index| {
                let mut subtree = vec![top_level_index];
                let mut next = 0;
                while let Some(&index) = subtree.get(next) {
                    subtree.extend(&self.grids[index].child_indices);
                    next += 1;
                }
                subtree
            })
            .collect()
    }

    pub fn grid_at(&self, grid_type: Option<&str>, point: LambdaPhi) -> Option<usize> {
        // grids.cpp GenericShiftGridSet::gridAt and GenericShiftGrid::gridAt test extents with no tolerance, and the type at the top level only
        let contains = |index: &usize| self.grids[*index].raster.extent.contains(point, 0.0);
        let mut index = self.top_level_indices.iter().copied().find(|index| {
            grid_type
                .is_none_or(|grid_type| self.grids[*index].grid_type.as_deref() == Some(grid_type))
                && contains(index)
        })?;
        while let Some(child) = self.grids[index]
            .child_indices
            .iter()
            .copied()
            .find(contains)
        {
            index = child;
        }
        Some(index)
    }
}

pub(super) fn generic_shift_grids(
    name: &str,
    rasters: &[Arc<GeoTiffRaster>],
) -> GenericShiftGridSet {
    // grids.cpp GTiffGenericGridShiftSet::open, where the first IFD always becomes the first top level grid
    let first = &rasters[0];
    let first_has_type = first.metadata_item("TYPE", None).is_some();
    let mut grids: Vec<GenericShiftGrid> = rasters
        .iter()
        .enumerate()
        .map(|(position, raster)| {
            let inherits =
                position > 0 && first_has_type && raster.metadata_item("TYPE", None).is_none();
            let type_raster = if inherits { first } else { raster };
            GenericShiftGrid {
                raster: Arc::clone(raster),
                first_grid: inherits.then(|| Arc::clone(first)),
                grid_type: type_raster.metadata_item("TYPE", None).map(str::to_string),
                child_indices: Vec::new(),
            }
        })
        .collect();
    let tree = {
        let entries: Vec<TreeEntry<'_>> = grids
            .iter()
            .map(|grid| TreeEntry {
                extent: grid.raster.extent,
                grid_name: grid.raster.metadata_item("grid_name", None),
                parent_grid_name: grid.raster.metadata_item("parent_grid_name", None),
                grid_type: grid.grid_type.as_deref(),
            })
            .collect();
        grid_tree(&entries)
    };
    for (grid, children) in grids.iter_mut().zip(tree.child_indices) {
        grid.child_indices = children;
    }
    GenericShiftGridSet {
        name: name.to_string(),
        grids,
        top_level_indices: tree.top_level_indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::horizontal_shift_grid::GridFile;
    use crate::horizontal_shift_grid::reader::read_grid_file;

    #[test]
    fn loaded_grids_report_the_type_of_their_metadata() {
        let name = "gridshift_mixed_types.tif";
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/horizontal_shift_grid/gridshift_mixed_types.tif"
        ))
        .unwrap();
        let GridFile::GeoTiff(rasters) = read_grid_file(name, &bytes).unwrap() else {
            panic!("{name} is not read as a GeoTIFF");
        };
        let grids = generic_shift_grids(name, &rasters);
        let types: Vec<Option<&str>> = grids
            .grids
            .iter()
            .map(|grid| grid.grid_type.as_deref())
            .collect();
        assert_eq!(
            types,
            [Some("GEOGRAPHIC_3D_OFFSET"), Some("HORIZONTAL_OFFSET")]
        );
        for grid in &grids.grids {
            assert_eq!(grid.grid_type.as_deref(), grid.metadata_item("TYPE", None));
        }
    }
}
