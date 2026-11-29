pub use crate::registry::{
    CrsKind, CrsMetadata, DatumAlias, Extent, ExtentBounds, applies_at, datum_aliases, metadata,
    provenance_json,
};

/// Parse a simple WKT CRS string and extract the EPSG code.
///
/// Supports WKT1 and WKT2 patterns like:
/// - `AUTHORITY["EPSG","4326"]`
/// - `ID["EPSG",4326]`
pub fn parse_wkt_epsg(wkt: &str) -> Option<u32> {
    // Try WKT1: AUTHORITY["EPSG","CODE"]. Nested nodes (datum, spheroid) carry
    // their own AUTHORITY, and the CRS's own one closes the string, so take the last.
    if let Some(idx) = wkt.rfind("AUTHORITY[\"EPSG\"") {
        let after = &wkt[idx..];
        if let Some(start) = after.find(",\"") {
            let rest = &after[start + 2..];
            if let Some(end) = rest.find('"') {
                return rest[..end].parse().ok();
            }
        }
    }

    // Try WKT2: ID["EPSG",CODE], same last-one-wins reasoning as AUTHORITY
    if let Some(idx) = wkt.rfind("ID[\"EPSG\"") {
        let after = &wkt[idx..];
        if let Some(start) = after.find(',') {
            let rest = &after[start + 1..];
            if let Some(end) = rest.find(']') {
                return rest[..end].trim().parse().ok();
            }
        }
    }

    // Try EPSG:CODE pattern
    if let Some(idx) = wkt.find("EPSG:") {
        let rest = &wkt[idx + 5..];
        let code_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        return code_str.parse().ok();
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_wkt1_epsg() {
        let wkt = r#"GEOGCS["WGS 84",DATUM["WGS_1984"],AUTHORITY["EPSG","4326"]]"#;
        assert_eq!(parse_wkt_epsg(wkt), Some(4326));
    }

    #[test]
    fn test_parse_wkt1_nested_authorities_take_crs_code() {
        let wkt = r#"PROJCS["NAD83 / UTM zone 18N",GEOGCS["NAD83",DATUM["North_American_Datum_1983",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]],AUTHORITY["EPSG","6269"]],AUTHORITY["EPSG","4269"]],PROJECTION["Transverse_Mercator"],AUTHORITY["EPSG","26918"]]"#;
        assert_eq!(parse_wkt_epsg(wkt), Some(26918));
    }

    #[test]
    fn test_parse_wkt2_epsg() {
        let wkt = r#"PROJCRS["WGS 84 / UTM zone 32N",ID["EPSG",32632]]"#;
        assert_eq!(parse_wkt_epsg(wkt), Some(32632));
    }

    #[test]
    fn test_parse_epsg_colon() {
        assert_eq!(parse_wkt_epsg("EPSG:3857"), Some(3857));
    }

    #[test]
    fn test_parse_no_epsg() {
        assert_eq!(parse_wkt_epsg("some random string"), None);
    }
}
