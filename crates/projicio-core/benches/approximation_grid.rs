use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use projicio_core::{Bounds, Coord3d, Transform, horizontal_shift_grid};

struct Case {
    from: &'static str,
    to: &'static str,
    bounds: Bounds,
    maximum_errors: [f64; 2],
}

const MAXIMUM_ERRORS_IN_METRES: [f64; 2] = [0.01, 1.0];
const MAXIMUM_ERRORS_IN_DEGREES: [f64; 2] = [1e-7, 1e-5];

const CASES: [Case; 6] = [
    Case {
        from: "EPSG:4326",
        to: "EPSG:3857",
        bounds: Bounds {
            min_x: 5.0,
            min_y: 45.0,
            max_x: 10.0,
            max_y: 50.0,
        },
        maximum_errors: MAXIMUM_ERRORS_IN_METRES,
    },
    Case {
        from: "EPSG:4326",
        to: "EPSG:32632",
        bounds: Bounds {
            min_x: 6.0,
            min_y: 45.0,
            max_x: 12.0,
            max_y: 50.0,
        },
        maximum_errors: MAXIMUM_ERRORS_IN_METRES,
    },
    Case {
        from: "EPSG:3857",
        to: "EPSG:32632",
        bounds: Bounds {
            min_x: 800_000.0,
            min_y: 5_800_000.0,
            max_x: 1_100_000.0,
            max_y: 6_100_000.0,
        },
        maximum_errors: MAXIMUM_ERRORS_IN_METRES,
    },
    Case {
        from: "EPSG:32632",
        to: "EPSG:4326",
        bounds: Bounds {
            min_x: 400_000.0,
            min_y: 5_000_000.0,
            max_x: 500_000.0,
            max_y: 5_100_000.0,
        },
        maximum_errors: MAXIMUM_ERRORS_IN_DEGREES,
    },
    Case {
        from: "EPSG:4289",
        to: "EPSG:4326",
        bounds: Bounds {
            min_x: 4.0,
            min_y: 51.0,
            max_x: 6.0,
            max_y: 53.0,
        },
        maximum_errors: MAXIMUM_ERRORS_IN_DEGREES,
    },
    Case {
        from: "EPSG:4267",
        to: "EPSG:4269",
        bounds: Bounds {
            min_x: -100.0,
            min_y: 35.0,
            max_x: -98.0,
            max_y: 37.0,
        },
        maximum_errors: MAXIMUM_ERRORS_IN_DEGREES,
    },
];

const LATTICE_SIDES: [usize; 2] = [100, 1000];

fn lattice(bounds: &Bounds, side: usize) -> Vec<Coord3d> {
    let step =
        |low: f64, high: f64, index: usize| low + (high - low) * (index as f64 + 0.5) / side as f64;
    (0..side * side)
        .map(|index| {
            Coord3d::new(
                step(bounds.min_x, bounds.max_x, index % side),
                step(bounds.min_y, bounds.max_y, index / side),
                0.0,
            )
        })
        .collect()
}

fn bench_approximation_grid(criterion: &mut Criterion) {
    horizontal_shift_grid::register_file(
        "conus",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/proj-gie/tests/conus"
        ),
    )
    .unwrap();
    for case in CASES {
        let transform = Transform::new(case.from, case.to).unwrap();
        let mut group = criterion.benchmark_group(format!("{} to {}", case.from, case.to));
        group
            .sample_size(20)
            .warm_up_time(Duration::from_millis(500))
            .measurement_time(Duration::from_secs(2));
        let grids = case.maximum_errors.map(|maximum_error| {
            let build = || {
                transform
                    .approximation_grid(case.bounds, maximum_error)
                    .unwrap()
            };
            let grid = build();
            let name = format!("grid {maximum_error:e}, {} cells", grid.cell_count());
            group.bench_function(format!("{name}, build"), |bencher| bencher.iter(build));
            (name, grid)
        });
        for side in LATTICE_SIDES {
            let points = lattice(&case.bounds, side);
            let columns: (Vec<f64>, Vec<f64>) =
                points.iter().map(|point| (point.x, point.y)).unzip();
            group.throughput(Throughput::Elements(points.len() as u64));
            group.bench_function(BenchmarkId::new("convert", points.len()), |bencher| {
                bencher.iter(|| {
                    for point in &points {
                        black_box(transform.convert(*point).unwrap());
                    }
                })
            });
            group.bench_function(
                BenchmarkId::new("convert_in_place", points.len()),
                |bencher| {
                    bencher.iter_batched_ref(
                        || points.clone(),
                        |output| transform.convert_in_place(output).unwrap(),
                        BatchSize::LargeInput,
                    )
                },
            );
            for (name, grid) in &grids {
                group.bench_function(
                    BenchmarkId::new(format!("{name}, convert"), points.len()),
                    |bencher| {
                        bencher.iter(|| {
                            for point in &points {
                                black_box(grid.convert(*point).unwrap());
                            }
                        })
                    },
                );
                group.bench_function(
                    BenchmarkId::new(format!("{name}, convert_columns"), points.len()),
                    |bencher| {
                        bencher.iter_batched_ref(
                            || columns.clone(),
                            |(x, y)| grid.convert_columns(x, y).unwrap(),
                            BatchSize::LargeInput,
                        )
                    },
                );
            }
        }
    }
}

criterion_group!(benches, bench_approximation_grid);
criterion_main!(benches);
