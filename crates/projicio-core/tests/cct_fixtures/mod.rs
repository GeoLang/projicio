use projicio_core::horizontal_shift_grid::{self, epsg_grid_operation};
use projicio_core::{DatumTransformation, GeodeticCoord};

pub fn data_path(file_name: &str) -> String {
    format!(
        "{}/tests/data/horizontal_shift_grid/{file_name}",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn rows(code: u32, kind: &str) -> Vec<[f64; 4]> {
    let text = std::fs::read_to_string(data_path(&format!("epsg_{code}.{kind}.txt"))).unwrap();
    text.lines()
        .map(|line| {
            let numbers: Vec<f64> = line
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect();
            <[f64; 4]>::try_from(numbers).unwrap()
        })
        .collect()
}

pub struct EpsgCase<'a> {
    pub code: u32,
    // a name the operation's grid alternatives accept, which the grid registers under
    pub grid_name: &'a str,
    pub grid_path: &'a str,
    pub tolerance_degrees: f64,
}

pub fn check_against_cct(case: EpsgCase) -> Box<dyn DatumTransformation + Send + Sync> {
    horizontal_shift_grid::register_file(case.grid_name, case.grid_path).unwrap();
    let transformation = epsg_grid_operation(case.code)
        .unwrap()
        .transformation()
        .unwrap();
    let input = rows(case.code, "input");
    let forward = rows(case.code, "cct_forward");
    let inverse = rows(case.code, "cct_inverse");
    assert!(!input.is_empty() && input.len() == forward.len() && input.len() == inverse.len());
    // cct rows are latitude then longitude in degrees
    let point = |row: &[f64; 4]| GeodeticCoord {
        longitude: row[1].to_radians(),
        latitude: row[0].to_radians(),
        height: row[2],
    };
    let assert_row = |direction: &str, row: usize, got: GeodeticCoord, expected: &[f64; 4]| {
        let longitude = got.longitude.to_degrees();
        let latitude = got.latitude.to_degrees();
        assert!(
            (longitude - expected[1]).abs() < case.tolerance_degrees
                && (latitude - expected[0]).abs() < case.tolerance_degrees,
            "EPSG:{} {direction} row {row} from {}: got latitude {latitude} longitude {longitude}, cct {expected:?}",
            case.code,
            case.grid_name
        );
    };
    for (row, (given, expected)) in input.iter().zip(&forward).enumerate() {
        let got = transformation.forward(point(given), None).unwrap();
        assert_row("forward", row, got, expected);
    }
    for (row, (given, expected)) in forward.iter().zip(&inverse).enumerate() {
        let got = transformation.inverse(point(given), None).unwrap();
        assert_row("inverse", row, got, expected);
    }
    transformation
}
