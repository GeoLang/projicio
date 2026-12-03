// adapted from PROJ src/grids.cpp (MIT), see LICENSES/PROJ-MIT.txt

use std::f64::consts::PI;
use std::sync::Arc;

use super::geotiff::GeoTiffRaster;
use super::grid::{Extent, outside_grid};
use crate::Error;
use crate::projection::epsg_method::LambdaPhi;

pub(super) enum VerticalShiftValues {
    // gtx heights row by row from the south edge, each row west to east
    Gtx(Vec<f32>),
    GeoTiff {
        raster: Arc<GeoTiffRaster>,
        band: usize,
    },
}

pub(super) struct VerticalShiftGrid {
    pub width: usize,
    pub height: usize,
    pub extent: Extent,
    pub values: VerticalShiftValues,
    pub child_indices: Vec<usize>,
}

impl VerticalShiftGrid {
    fn values_at(&self, nodes: [(usize, usize); 4]) -> Result<[f32; 4], Error> {
        match &self.values {
            VerticalShiftValues::Gtx(heights) => {
                Ok(nodes.map(|(column, row)| heights[row * self.width + column]))
            }
            VerticalShiftValues::GeoTiff { raster, band } => {
                let mut reader = raster.block_reader();
                let mut values = [0.0; 4];
                for (value, (column, row)) in values.iter_mut().zip(nodes) {
                    [*value] = reader.values([*band], column, row)?;
                }
                Ok(values)
            }
        }
    }

    fn is_nodata(&self, value: f32, multiplier: f64) -> bool {
        // grids.cpp GTXVerticalShiftGrid::isNodata
        const GTX_NODATA: f32 = -88.8888;
        match &self.values {
            // gtx files mark nodata as -88.8888, and naptrans2008.gtx as -2147479936
            VerticalShiftValues::Gtx(_) => {
                (f64::from(value) * multiplier).abs() > 1000.0 || value == GTX_NODATA
            }
            VerticalShiftValues::GeoTiff { raster, .. } => raster.is_nodata(value),
        }
    }
}

fn spans_full_world_longitude(extent: &Extent) -> bool {
    // grids.cpp ExtentAndRes::fullWorldLongitude
    extent.east - extent.west + extent.resolution_x >= 2.0 * PI - 1e-10
}

pub(super) struct VerticalShiftGridSet {
    pub name: String,
    pub grids: Vec<VerticalShiftGrid>,
    pub top_level_indices: Vec<usize>,
}

impl VerticalShiftGridSet {
    fn grid_at(&self, point: LambdaPhi) -> Option<&VerticalShiftGrid> {
        // grids.cpp VerticalShiftGridSet::gridAt and VerticalShiftGrid::gridAt test extents with no tolerance
        let contains = |index: usize| self.grids[index].extent.contains(point, 0.0);
        let mut index = self
            .top_level_indices
            .iter()
            .copied()
            .find(|&index| contains(index))?;
        while let Some(child) = self.grids[index]
            .child_indices
            .iter()
            .copied()
            .find(|&child| contains(child))
        {
            index = child;
        }
        Some(&self.grids[index])
    }

    pub fn covers(&self, point: LambdaPhi) -> bool {
        self.grid_at(point).is_some()
    }

    pub fn value(&self, point: LambdaPhi, multiplier: f64) -> Result<f64, Error> {
        // grids.cpp read_vgrid_value
        let outside = || outside_grid(&self.name, point);
        let grid = self.grid_at(point).ok_or_else(outside)?;
        let extent = &grid.extent;
        let full_world = spans_full_world_longitude(extent);
        let width = grid.width as f64;
        let inverse_resolution_x = 1.0 / extent.resolution_x;
        let inverse_resolution_y = 1.0 / extent.resolution_y;
        let past_west_or_east = point.lambda < extent.west || point.lambda > extent.east;
        let column_position = if full_world && past_west_or_east {
            let position = (point.lambda - extent.west) * inverse_resolution_x;
            ((position + width) % width + width) % width
        } else if point.lambda < extent.west {
            (point.lambda + 2.0 * PI - extent.west) * inverse_resolution_x
        } else if point.lambda > extent.east {
            (point.lambda - 2.0 * PI - extent.west) * inverse_resolution_x
        } else {
            (point.lambda - extent.west) * inverse_resolution_x
        };
        let row_position = (point.phi - extent.south) * inverse_resolution_y;
        let column = column_position.floor();
        let row = row_position.floor();
        // read_vgrid_value raises outside the grid for a column off the grid
        let on_grid = (0.0..width).contains(&column) && (0.0..grid.height as f64).contains(&row);
        if !on_grid {
            return Err(outside());
        }
        let fraction_x = column_position - column;
        let fraction_y = row_position - row;
        let (column, row) = (column as usize, row as usize);
        let next_column = if column + 1 < grid.width {
            column + 1
        } else if full_world {
            0
        } else {
            grid.width - 1
        };
        let next_row = if row + 1 < grid.height {
            row + 1
        } else {
            grid.height - 1
        };
        let fraction_xy = fraction_x * fraction_y;
        let nodes = [
            (column, row, 1.0 - fraction_x - fraction_y + fraction_xy),
            (next_column, row, fraction_x - fraction_xy),
            (column, next_row, fraction_y - fraction_xy),
            (next_column, next_row, fraction_xy),
        ];
        let values = grid.values_at(nodes.map(|(column, row, _)| (column, row)))?;
        let mut weighted_sum = 0.0;
        let mut total_weight = 0.0;
        let mut valid_count = 0;
        for (value, (_, _, weight)) in values.into_iter().zip(nodes) {
            if grid.is_nodata(value, multiplier) {
                continue;
            }
            weighted_sum += f64::from(value) * weight;
            total_weight += weight;
            valid_count += 1;
        }
        let value = match valid_count {
            4 => weighted_sum,
            0 => {
                return Err(Error::GridError(format!(
                    "longitude {} latitude {} falls in a cell of grid {} that has no data",
                    point.lambda.to_degrees(),
                    point.phi.to_degrees(),
                    self.name
                )));
            }
            _ => weighted_sum / total_weight,
        };
        Ok(value * multiplier)
    }
}
