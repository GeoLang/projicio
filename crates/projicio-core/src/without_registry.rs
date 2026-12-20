pub(crate) mod registry {
    pub(crate) use projicio_epsg_format::records::{
        Authority, AuthorityCode, CelestialBodyRecord, CrsCode, CrsDefinitionKind,
        CrsDefinitionRecord, DatumRecord, GeodeticCrsType, ObjectCode, OperationKind,
        OperationRecord, VerticalDatumRecord,
    };

    pub(crate) fn celestial_bodies() -> &'static [CelestialBodyRecord<'static>] {
        &[]
    }

    pub(crate) fn crs_definition(_code: u32) -> Option<&'static CrsDefinitionRecord<'static>> {
        None
    }

    pub(crate) fn geodetic_datum(_code: u32) -> Option<&'static DatumRecord<'static>> {
        None
    }

    pub(crate) fn vertical_datum(_code: u32) -> Option<&'static VerticalDatumRecord<'static>> {
        None
    }

    pub(crate) fn coordinate_operations() -> &'static [OperationRecord<'static>] {
        &[]
    }
}

pub(crate) mod authority_factory {
    use super::registry::{CrsCode, ObjectCode};
    use crate::Error;
    use crate::iso19111::Crs;
    use crate::iso19111::datum::{DatumEnsemble, GeodeticReferenceFrame, VerticalReferenceFrame};

    fn not_found(kind: &'static str, code: impl std::fmt::Display) -> Error {
        Error::NoSuchAuthorityCode {
            kind,
            code: code.to_string(),
        }
    }

    pub(crate) fn create_coordinate_reference_system(code: u32) -> Result<Crs, Error> {
        Err(not_found("CRS", format!("EPSG:{code}")))
    }

    pub(crate) fn create_coordinate_reference_system_of(code: CrsCode<'_>) -> Result<Crs, Error> {
        Err(not_found("CRS", code))
    }

    pub(crate) fn crs_code<'a>(authority: &str, code: &'a str) -> Result<CrsCode<'a>, Error> {
        Err(not_found("CRS", format!("{authority}:{code}")))
    }

    pub(crate) fn object_code<'a>(
        kind: &'static str,
        authority: &str,
        code: &'a str,
    ) -> Result<ObjectCode<'a>, Error> {
        Err(not_found(kind, format!("{authority}:{code}")))
    }

    pub(crate) fn create_geodetic_datum(code: u32) -> Result<GeodeticReferenceFrame, Error> {
        Err(not_found("geodetic datum", format!("EPSG:{code}")))
    }

    pub(crate) fn create_geodetic_datum_of(
        code: ObjectCode<'_>,
    ) -> Result<GeodeticReferenceFrame, Error> {
        Err(not_found("geodetic datum", code))
    }

    pub(crate) fn create_datum_ensemble(code: u32) -> Result<DatumEnsemble, Error> {
        Err(not_found("datum ensemble", format!("EPSG:{code}")))
    }

    pub(crate) fn create_vertical_datum_ensemble(
        code: u32,
    ) -> Result<DatumEnsemble<VerticalReferenceFrame>, Error> {
        Err(not_found("datum ensemble", format!("EPSG:{code}")))
    }

    pub(crate) fn create_vertical_datum_of(
        code: ObjectCode<'_>,
    ) -> Result<VerticalReferenceFrame, Error> {
        Err(not_found("vertical datum", code))
    }
}

pub(crate) mod identify {
    use super::registry::ObjectCode;
    use crate::Error;
    use crate::iso19111::datum::{DatumKind, Ellipsoid};
    use crate::iso19111::{Crs, GeographicCrs};
    use projicio_epsg_format::records::GeodeticCrsType;

    pub(crate) fn epsg_projected_crs_codes_named(_name: &str) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }

    pub(crate) fn first_datum_named(
        _name: &str,
    ) -> Result<Option<(DatumKind, ObjectCode<'static>)>, Error> {
        Ok(None)
    }

    pub(crate) fn first_ellipsoid_named(_name: &str) -> Result<Option<Ellipsoid>, Error> {
        Ok(None)
    }

    pub(crate) fn first_epsg_geographic_crs_named(
        _crs: &GeographicCrs,
        _geodetic_type: GeodeticCrsType,
    ) -> Option<GeographicCrs> {
        None
    }

    pub(crate) fn only_full_epsg_match(_crs: &Crs) -> Result<Option<Crs>, Error> {
        Ok(None)
    }

    pub(crate) fn registered_ensemble_code_named(_name: &str) -> Option<u32> {
        None
    }
}
