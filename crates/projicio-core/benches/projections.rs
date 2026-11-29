use criterion::{Criterion, criterion_group, criterion_main};
use projicio_core::*;
use std::hint::black_box;

fn bench_web_mercator_forward(c: &mut Criterion) {
    let transform = Transform::new("EPSG:4326", "EPSG:3857").unwrap();
    c.bench_function("web_mercator_forward", |b| {
        b.iter(|| transform.convert(black_box(Coord3d::new(-0.1, 51.5, 0.0))))
    });
}

fn bench_utm_forward(c: &mut Criterion) {
    let transform = Transform::new("EPSG:4326", "EPSG:32630").unwrap();
    c.bench_function("utm_zone30_forward", |b| {
        b.iter(|| transform.convert(black_box(Coord3d::new(-0.1, 51.5, 0.0))))
    });
}

fn bench_geocentric_conversion_forward(c: &mut Criterion) {
    let conversion = GeocentricConversion::new(&Ellipsoid::WGS84).unwrap();
    c.bench_function("geocentric_conversion_forward", |b| {
        b.iter(|| {
            conversion.forward(black_box(GeodeticCoord {
                longitude: -0.1_f64.to_radians(),
                latitude: 51.5_f64.to_radians(),
                height: 0.0,
            }))
        })
    });
}

criterion_group!(
    benches,
    bench_web_mercator_forward,
    bench_utm_forward,
    bench_geocentric_conversion_forward
);
criterion_main!(benches);
