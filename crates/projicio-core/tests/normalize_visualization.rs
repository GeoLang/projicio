use projicio_core::iso19111::Crs;

// projinfo -q -o PROJJSON <input>, then projinfo --normalize-axis-order -q -o PROJJSON on that projjson
const CASES: [(&str, &str, &str); 7] = [
    (
        "EPSG:4326",
        include_str!("data/projjson/epsg_4326.json"),
        include_str!("data/normalize_visualization/epsg_4326_normalized.json"),
    ),
    (
        "EPSG:31466",
        include_str!("data/normalize_visualization/epsg_31466.json"),
        include_str!("data/normalize_visualization/epsg_31466_normalized.json"),
    ),
    (
        "EPSG:32661",
        include_str!("data/normalize_visualization/epsg_32661.json"),
        include_str!("data/normalize_visualization/epsg_32661_normalized.json"),
    ),
    (
        "EPSG:9518",
        include_str!("data/projjson/epsg_9518.json"),
        include_str!("data/normalize_visualization/epsg_9518_normalized.json"),
    ),
    (
        "projinfo --boundcrs-to-wgs84 EPSG:4807",
        include_str!("data/normalize_visualization/epsg_4807_bound_to_wgs84.json"),
        include_str!("data/normalize_visualization/epsg_4807_bound_to_wgs84_normalized.json"),
    ),
    (
        "EPSG:5801",
        include_str!("data/normalize_visualization/epsg_5801.json"),
        include_str!("data/normalize_visualization/epsg_5801_normalized.json"),
    ),
    (
        "EPSG:3857",
        include_str!("data/projjson/epsg_3857.json"),
        include_str!("data/projjson/epsg_3857.json"),
    ),
];

#[test]
fn normalized_crs_writes_the_projjson_projinfo_writes() {
    for (name, projjson, expected) in CASES {
        let crs = Crs::from_projjson(projjson).unwrap_or_else(|error| panic!("{name}: {error}"));
        let normalized = crs
            .normalized_for_visualization()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            normalized.to_projjson(),
            expected.trim_end_matches('\n'),
            "{name}"
        );
    }
}
