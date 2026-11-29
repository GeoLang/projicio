use projicio_core::iso19111::authority_factory::create_coordinate_reference_system;
use projicio_core::iso19111::{CompoundCrs, Crs};

pub fn compound(horizontal_code: u32, vertical_code: u32) -> Crs {
    // cs2cs builds EPSG:a+b as a compound CRS named after its two components
    let horizontal = create_coordinate_reference_system(horizontal_code).unwrap();
    let vertical = create_coordinate_reference_system(vertical_code).unwrap();
    Crs::Compound(CompoundCrs {
        name: format!("{} + {}", horizontal.name(), vertical.name()),
        identifiers: Vec::new(),
        remarks: String::new(),
        domains: Vec::new(),
        components: vec![horizontal, vertical],
    })
}
