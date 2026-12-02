// adapted from PROJ src/transformations/helmert.cpp (helmert_forward, helmert_reverse, update_parameters) (MIT), see LICENSES/PROJ-MIT.txt

pub(super) struct PlanarHelmert {
    pub(super) translation: [f64; 2],
    pub(super) rotation_radians: f64,
    pub(super) rotation_radians_per_year: f64,
    pub(super) scale_factor: f64,
    pub(super) scale_factor_per_year: f64,
    pub(super) reference_epoch: f64,
}

impl PlanarHelmert {
    fn rotation_and_scale_at(&self, time: f64) -> (f64, f64) {
        // helmert.cpp evaluates the rates at t_epoch for a point without a time
        let elapsed_years = if time == f64::INFINITY {
            0.0
        } else {
            time - self.reference_epoch
        };
        (
            self.rotation_radians + self.rotation_radians_per_year * elapsed_years,
            self.scale_factor + self.scale_factor_per_year * elapsed_years,
        )
    }

    pub(super) fn forward(&self, [x, y]: [f64; 2], time: f64) -> [f64; 2] {
        let (rotation, scale) = self.rotation_and_scale_at(time);
        let cosine = rotation.cos() * scale;
        let sine = rotation.sin() * scale;
        [
            cosine * x + sine * y + self.translation[0],
            -sine * x + cosine * y + self.translation[1],
        ]
    }

    pub(super) fn inverse(&self, [x, y]: [f64; 2], time: f64) -> [f64; 2] {
        let (rotation, scale) = self.rotation_and_scale_at(time);
        let cosine = rotation.cos() / scale;
        let sine = rotation.sin() / scale;
        let x = x - self.translation[0];
        let y = y - self.translation[1];
        [x * cosine - y * sine, x * sine + y * cosine]
    }
}
