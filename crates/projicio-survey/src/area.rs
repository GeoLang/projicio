use thiserror::Error;

use crate::{Side, Traverse, Turn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum NoArea {
    #[error("the end is not the start")]
    EndIsNotStart,

    #[error("{first} and {second} cross or overlap")]
    SidesCross { first: Side, second: Side },
}

impl Traverse {
    pub fn area(&self) -> Result<f64, NoArea> {
        if !self.is_loop() {
            return Err(NoArea::EndIsNotStart);
        }
        if let Some((first, second)) = self.crossing_sides() {
            return Err(NoArea::SidesCross { first, second });
        }
        let points = self.points();
        let start = points[0];
        let straight_area: f64 = points
            .windows(2)
            .map(|side| {
                let (from, to) = (side[0], side[1]);
                (from.easting - start.easting) * (to.northing - start.northing)
                    - (to.easting - start.easting) * (from.northing - start.northing)
            })
            .sum::<f64>()
            / 2.0;
        let segments: f64 = self
            .legs()
            .iter()
            .filter_map(|leg| leg.curve)
            .map(|(curve, turn)| match turn {
                Turn::Left => curve.segment_area(),
                Turn::Right => -curve.segment_area(),
            })
            .sum();
        Ok((straight_area + segments).abs())
    }
}
