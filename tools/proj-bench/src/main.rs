use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::hint::black_box;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use projicio_core::horizontal_shift_grid::register_from_directory;
use projicio_core::{Coord3d, CrsToCrsOptions, Transform};

#[link(name = "proj")]
unsafe extern "C" {
    fn proj_context_create() -> *mut c_void;
    fn proj_context_destroy(context: *mut c_void);
    fn proj_context_errno(context: *mut c_void) -> c_int;
    fn proj_context_errno_string(context: *mut c_void, error: c_int) -> *const c_char;
    fn proj_create_crs_to_crs(
        context: *mut c_void,
        source: *const c_char,
        target: *const c_char,
        area: *mut c_void,
    ) -> *mut c_void;
    fn proj_normalize_for_visualization(
        context: *mut c_void,
        operation: *const c_void,
    ) -> *mut c_void;
    fn proj_destroy(operation: *mut c_void) -> *mut c_void;
    fn proj_trans_generic(
        operation: *mut c_void,
        direction: c_int,
        x: *mut f64,
        x_stride: usize,
        x_count: usize,
        y: *mut f64,
        y_stride: usize,
        y_count: usize,
        z: *mut f64,
        z_stride: usize,
        z_count: usize,
        t: *mut f64,
        t_stride: usize,
        t_count: usize,
    ) -> usize;
}

const PJ_FWD: c_int = 1;

struct ProjContext(*mut c_void);

impl ProjContext {
    fn new() -> Self {
        Self(unsafe { proj_context_create() })
    }

    fn error(&self) -> String {
        let message = unsafe {
            CStr::from_ptr(proj_context_errno_string(
                self.0,
                proj_context_errno(self.0),
            ))
        };
        message.to_string_lossy().into_owned()
    }

    fn crs_to_crs(&self, from: &str, to: &str) -> ProjOperation {
        let from = CString::new(from).unwrap();
        let to = CString::new(to).unwrap();
        let raw = unsafe {
            proj_create_crs_to_crs(self.0, from.as_ptr(), to.as_ptr(), std::ptr::null_mut())
        };
        assert!(!raw.is_null(), "proj_create_crs_to_crs: {}", self.error());
        let normalized = unsafe { proj_normalize_for_visualization(self.0, raw) };
        unsafe { proj_destroy(raw) };
        assert!(
            !normalized.is_null(),
            "proj_normalize_for_visualization: {}",
            self.error()
        );
        ProjOperation(normalized)
    }
}

impl Drop for ProjContext {
    fn drop(&mut self) {
        unsafe { proj_context_destroy(self.0) }
    }
}

struct ProjOperation(*mut c_void);

impl Drop for ProjOperation {
    fn drop(&mut self) {
        unsafe { proj_destroy(self.0) };
    }
}

struct Pair {
    name: &'static str,
    from: &'static str,
    to: &'static str,
    // easting or longitude first, as Transform and proj_normalize_for_visualization take them
    x_range: (f64, f64),
    y_range: (f64, f64),
    grids: &'static [&'static str],
}

const NAD83_UTM_18N_ESRI_WKT: &str = r#"PROJCS["NAD_1983_UTM_Zone_18N",GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-75.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;

const PAIRS: [Pair; 6] = [
    Pair {
        name: "helmert",
        from: "EPSG:4289",
        to: "EPSG:4326",
        x_range: (3.5, 7.0),
        y_range: (50.8, 53.4),
        grids: &[],
    },
    Pair {
        name: "grid",
        from: "EPSG:4267",
        to: "EPSG:4269",
        // south of 40°N keeps every point out of the area of the Canadian NAD27 to NAD83 operations
        x_range: (-120.0, -76.0),
        y_range: (33.0, 40.0),
        grids: &[
            "us_noaa_conus.tif",
            "us_noaa_nadcon5_nad27_nad83_1986_conus.tif",
        ],
    },
    Pair {
        name: "projected",
        from: "EPSG:4326",
        to: "EPSG:32618",
        x_range: (-78.0, -72.0),
        y_range: (35.0, 45.0),
        grids: &[],
    },
    Pair {
        name: "lcc",
        from: "EPSG:4171",
        to: "EPSG:2154",
        x_range: (-5.0, 10.0),
        y_range: (41.0, 52.0),
        grids: &[],
    },
    Pair {
        name: "mercator",
        from: "EPSG:4326",
        to: "EPSG:3395",
        x_range: (-180.0, 180.0),
        y_range: (-80.0, 80.0),
        grids: &[],
    },
    Pair {
        name: "wkt",
        from: NAD83_UTM_18N_ESRI_WKT,
        to: "EPSG:4269",
        x_range: (300_000.0, 700_000.0),
        y_range: (4_000_000.0, 4_800_000.0),
        grids: &[],
    },
];

const LATTICE_SIDE: usize = 500;
const BUILD_REPEATS: usize = 20;
const BATCH_RUNS: usize = 5;

fn lattice(pair: &Pair) -> Vec<Coord3d> {
    let step = |(low, high): (f64, f64), index: usize| {
        low + (high - low) * index as f64 / (LATTICE_SIDE - 1) as f64
    };
    (0..LATTICE_SIDE)
        .flat_map(|row| {
            (0..LATTICE_SIDE).map(move |column| {
                Coord3d::new(step(pair.x_range, column), step(pair.y_range, row), 0.0)
            })
        })
        .collect()
}

fn median(mut durations: Vec<Duration>) -> Duration {
    durations.sort();
    durations[durations.len() / 2]
}

fn timed<T>(run: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = run();
    (value, start.elapsed())
}

struct Run {
    first_build: Duration,
    repeat_build: Duration,
    batch: Duration,
    output: Vec<[f64; 2]>,
}

fn projicio_run(pair: &Pair, points: &[Coord3d]) -> Run {
    let build = || {
        Transform::new(pair.from, pair.to).unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name))
    };
    let (transform, first_build) = timed(build);
    let repeat_build = median(
        (0..BUILD_REPEATS)
            .map(|_| timed(|| black_box(build())).1)
            .collect(),
    );
    let mut output = Vec::new();
    let batch = median(
        (0..BATCH_RUNS)
            .map(|_| {
                output = points.to_vec();
                let (converted, elapsed) =
                    timed(|| transform.convert_in_place(black_box(&mut output)));
                converted.unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name));
                elapsed
            })
            .collect(),
    );
    Run {
        first_build,
        repeat_build,
        batch,
        output: output.iter().map(|point| [point.x, point.y]).collect(),
    }
}

fn projicio_threads_batch(pair: &Pair, points: &[Coord3d], threads: NonZeroUsize) -> Duration {
    let transform = Transform::new(pair.from, pair.to)
        .unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name));
    median(
        (0..BATCH_RUNS)
            .map(|_| {
                let mut output = points.to_vec();
                let (converted, elapsed) = timed(|| {
                    transform.convert_in_place_on_threads(black_box(&mut output), threads)
                });
                converted.unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name));
                elapsed
            })
            .collect(),
    )
}

fn projicio_scalar_batch(pair: &Pair, points: &[Coord3d]) -> (Duration, Vec<[f64; 2]>) {
    let options = CrsToCrsOptions {
        simd_batches: false,
        ..CrsToCrsOptions::default()
    };
    let transform = Transform::with_options(pair.from, pair.to, options)
        .unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name));
    let mut output = Vec::new();
    let batch = median(
        (0..BATCH_RUNS)
            .map(|_| {
                output = points.to_vec();
                let (converted, elapsed) =
                    timed(|| transform.convert_in_place(black_box(&mut output)));
                converted.unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name));
                elapsed
            })
            .collect(),
    );
    (
        batch,
        output.iter().map(|point| [point.x, point.y]).collect(),
    )
}

fn proj_run(context: &ProjContext, pair: &Pair, points: &[Coord3d]) -> Run {
    let (operation, first_build) = timed(|| context.crs_to_crs(pair.from, pair.to));
    let repeat_build = median(
        (0..BUILD_REPEATS)
            .map(|_| timed(|| black_box(context.crs_to_crs(pair.from, pair.to))).1)
            .collect(),
    );
    let count = points.len();
    let stride = size_of::<f64>();
    let mut x = Vec::new();
    let mut y = Vec::new();
    let batch = median(
        (0..BATCH_RUNS)
            .map(|_| {
                x = points.iter().map(|point| point.x).collect();
                y = points.iter().map(|point| point.y).collect();
                let mut z: Vec<f64> = points.iter().map(|point| point.z).collect();
                let (transformed, elapsed) = timed(|| unsafe {
                    proj_trans_generic(
                        operation.0,
                        PJ_FWD,
                        x.as_mut_ptr(),
                        stride,
                        count,
                        y.as_mut_ptr(),
                        stride,
                        count,
                        z.as_mut_ptr(),
                        stride,
                        count,
                        std::ptr::null_mut(),
                        0,
                        0,
                    )
                });
                assert_eq!(
                    transformed,
                    count,
                    "proj {}: {}",
                    pair.name,
                    context.error()
                );
                elapsed
            })
            .collect(),
    );
    // proj_trans_generic writes HUGE_VAL for a point it fails on
    let failed = x
        .iter()
        .chain(&y)
        .filter(|value| !value.is_finite())
        .count();
    assert_eq!(failed, 0, "proj {}: {failed} coordinates failed", pair.name);
    Run {
        first_build,
        repeat_build,
        batch,
        output: x.into_iter().zip(y).map(|(x, y)| [x, y]).collect(),
    }
}

fn largest_difference(first: &[[f64; 2]], second: &[[f64; 2]]) -> f64 {
    first
        .iter()
        .zip(second)
        .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
        .fold(0.0, f64::max)
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let grid_directory = PathBuf::from(
        arguments
            .next()
            .expect("usage: proj-bench <grid directory> [helmert|grid|projected|lcc|mercator|wkt]"),
    );
    let only = arguments.next();
    if let Some(name) = &only {
        assert!(
            PAIRS.iter().any(|pair| pair.name == name),
            "no pair named {name}"
        );
    }
    let context = ProjContext::new();
    let threads = std::thread::available_parallelism().expect("the number of usable cores");
    println!(
        "{:<10} {:>12} {:>12} {:>12} {:>12} {:>10} {:>10} {:>12} {:>14} {:>10} {:>12}",
        "pair",
        "first new",
        "first PROJ",
        "repeat new",
        "repeat PROJ",
        "ns/pt",
        "PROJ ns/pt",
        "max diff",
        format!("{threads} thr ns/pt"),
        "scalar ns/pt",
        "scalar diff",
    );
    for pair in PAIRS
        .iter()
        .filter(|pair| only.as_deref().is_none_or(|name| name == pair.name))
    {
        for grid in pair.grids {
            register_from_directory(&grid_directory, grid)
                .unwrap_or_else(|e| panic!("projicio {}: {e}", pair.name));
        }
        let points = lattice(pair);
        let projicio = projicio_run(pair, &points);
        let proj = proj_run(&context, pair, &points);
        let on_threads = projicio_threads_batch(pair, &points, threads);
        let (scalar_batch, scalar_output) = projicio_scalar_batch(pair, &points);
        let nanoseconds_per_point = |batch: Duration| batch.as_nanos() as f64 / points.len() as f64;
        println!(
            "{:<10} {:>12.3?} {:>12.3?} {:>12.3?} {:>12.3?} {:>10.1} {:>10.1} {:>12.3e} {:>14.1} {:>10.1} {:>12.3e}",
            pair.name,
            projicio.first_build,
            proj.first_build,
            projicio.repeat_build,
            proj.repeat_build,
            nanoseconds_per_point(projicio.batch),
            nanoseconds_per_point(proj.batch),
            largest_difference(&projicio.output, &proj.output),
            nanoseconds_per_point(on_threads),
            nanoseconds_per_point(scalar_batch),
            largest_difference(&scalar_output, &proj.output),
        );
    }
}
