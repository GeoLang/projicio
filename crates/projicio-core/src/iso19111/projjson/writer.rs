// adapted from PROJ src/iso19111/io.cpp, crs.cpp, datum.cpp, coordinatesystem.cpp, common.cpp, metadata.cpp and operation/*.cpp (MIT), see LICENSES/PROJ-MIT.txt

use super::streaming_writer::StreamingWriter;
use crate::Error;
use crate::iso19111::common::{Measure, ObjectDomain, UnitOfMeasure, UnitType, leading_integer};
use crate::iso19111::coordinate_operation::{
    ConcatenatedOperation, CoordinateOperation, PointMotionOperation,
};
use crate::iso19111::coordinate_system::{CoordinateSystem, CoordinateSystemAxis, Meridian};
use crate::iso19111::crs::{
    BoundCrs, CompoundCrs, Criterion, Crs, DerivedGeodeticBaseCrs, DerivedGeodeticCrs,
    DerivedGeographicCrs, DerivedSingleBaseCrs, DerivedSingleCrs, GeodeticBaseCrs, GeodeticCrs,
    GeographicCrs, GeoidModel, ProjectedCrs, SingleCrs, VerticalCrs,
};
use crate::iso19111::datum::{
    DatumEnsemble, DynamicFrame, Ellipsoid, EllipsoidShape, EngineeringDatum, EnsembleMember,
    GeodeticDatum, GeodeticReferenceFrame, ParametricDatum, PrimeMeridian, TemporalDatum,
    VerticalDatum, VerticalReferenceFrame,
};
use crate::iso19111::metadata::{Identifier, authority_and_version};
use crate::iso19111::operation::{
    Conversion, OperationMethod, OperationParameterValue, ParameterValue, Transformation,
};
use crate::iso19111::wkt::interpolation_crs_parameter;
use crate::operation_factory::proj_string_text;

const PROJJSON_SCHEMA: &str = "https://proj.org/schemas/v0.7/projjson.schema.json";

// CPLJSonStreamingWriter's default precision for doubles
const DEFAULT_PRECISION: usize = 18;

struct Formatter {
    writer: StreamingWriter,
    stack_has_id: Vec<bool>,
    output_id_stack: Vec<bool>,
    allow_id_in_immediate_child: bool,
    omit_type_in_immediate_child: bool,
}

impl Formatter {
    fn new() -> Self {
        Self {
            writer: StreamingWriter::new(),
            stack_has_id: vec![false],
            output_id_stack: vec![true],
            allow_id_in_immediate_child: false,
            omit_type_in_immediate_child: false,
        }
    }

    fn output_id(&self) -> bool {
        *self
            .output_id_stack
            .last()
            .expect("output id stack starts non-empty")
    }

    fn output_usage(&self) -> bool {
        self.output_id() && self.output_id_stack.len() == 2
    }

    fn parent_has_id(&self) -> bool {
        *self.stack_has_id.last().expect("id stack starts non-empty")
    }

    fn object(&mut self, object_type: Option<&str>, has_id: bool, body: impl FnOnce(&mut Self)) {
        self.writer.start_object();
        if self.output_id_stack.len() == 1 {
            self.writer.add_key("$schema");
            self.writer.add_string(PROJJSON_SCHEMA);
        }
        if let Some(object_type) = object_type {
            if !self.omit_type_in_immediate_child {
                self.writer.add_key("type");
                self.writer.add_string(object_type);
            }
        }
        self.omit_type_in_immediate_child = false;
        // PROJ writes no id on an object whose parent has one, unless the parent allows it
        let root_outputs_id = self.output_id_stack[0];
        let output_id = if self.allow_id_in_immediate_child {
            self.allow_id_in_immediate_child = false;
            root_outputs_id
        } else {
            root_outputs_id && !self.parent_has_id()
        };
        self.output_id_stack.push(output_id);
        let has_id_in_stack = has_id || self.parent_has_id();
        self.stack_has_id.push(has_id_in_stack);

        body(self);

        self.writer.end_object();
        self.stack_has_id.pop();
        self.output_id_stack.pop();
    }

    fn array(&mut self, body: impl FnOnce(&mut Self)) {
        self.writer.start_array();
        body(self);
        self.writer.end_array();
    }

    fn key_string(&mut self, key: &str, value: &str) {
        self.writer.add_key(key);
        self.writer.add_string(value);
    }

    fn key_double(&mut self, key: &str, value: f64, precision: usize) {
        self.writer.add_key(key);
        self.writer.add_double(value, precision);
    }

    fn name_or_unnamed(&mut self, name: &str) {
        self.key_string("name", if name.is_empty() { "unnamed" } else { name });
    }
}

fn projjson_of(write: impl FnOnce(&mut Formatter)) -> String {
    let mut formatter = Formatter::new();
    write(&mut formatter);
    formatter.writer.into_string()
}

impl Crs {
    pub fn to_projjson(&self) -> String {
        projjson_of(|f| write_crs(f, self))
    }
}

impl GeodeticReferenceFrame {
    pub fn to_projjson(&self) -> String {
        projjson_of(|f| write_reference_frame(f, self))
    }
}

impl VerticalReferenceFrame {
    pub fn to_projjson(&self) -> String {
        projjson_of(|f| write_vertical_reference_frame(f, self))
    }
}

impl EngineeringDatum {
    pub fn to_projjson(&self) -> String {
        projjson_of(|f| write_engineering_datum(f, self))
    }
}

impl Conversion {
    pub fn to_projjson(&self) -> String {
        projjson_of(|f| write_conversion(f, self))
    }
}

fn write_identifier(f: &mut Formatter, identifier: &Identifier) {
    if identifier.code_space.is_empty() || identifier.code.is_empty() {
        return;
    }
    let versioned = authority_and_version(&identifier.code_space);
    f.object(None, false, |f| {
        f.key_string(
            "authority",
            versioned.map_or(identifier.code_space.as_str(), |authority| authority.name),
        );
        f.writer.add_key("code");
        match leading_integer(&identifier.code) {
            Some(code) => f.writer.add_integer(i64::from(code)),
            None => f.writer.add_string(&identifier.code),
        }
        let version = versioned
            .map(|authority| authority.version)
            .or(identifier.version.as_deref());
        if let Some(version) = version {
            f.writer.add_key("version");
            if version.parse::<f64>().is_ok_and(f64::is_finite) {
                f.writer.add_unquoted(version);
            } else {
                f.writer.add_string(version);
            }
        }
        if let Some(citation) = &identifier.authority_citation {
            if *citation != identifier.code_space {
                f.key_string("authority_citation", citation);
            }
        }
        if let Some(uri) = &identifier.uri {
            f.key_string("uri", uri);
        }
    });
}

fn write_ids(f: &mut Formatter, identifiers: &[Identifier]) {
    match identifiers {
        [] => {}
        [identifier] => {
            f.writer.add_key("id");
            write_identifier(f, identifier);
        }
        _ => {
            f.writer.add_key("ids");
            f.array(|f| {
                for identifier in identifiers {
                    write_identifier(f, identifier);
                }
            });
        }
    }
}

fn write_domain(f: &mut Formatter, domain: &ObjectDomain) {
    if let Some(scope) = &domain.scope {
        f.key_string("scope", scope);
    }
    let Some(extent) = &domain.domain_of_validity else {
        return;
    };
    if let Some(description) = &extent.description {
        f.key_string("area", description);
    }
    if let Some(bbox) = &extent.geographic_bounding_box {
        f.writer.add_key("bbox");
        f.writer.start_object();
        f.key_double("south_latitude", bbox.south_latitude, 15);
        f.key_double("west_longitude", bbox.west_longitude, 15);
        f.key_double("north_latitude", bbox.north_latitude, 15);
        f.key_double("east_longitude", bbox.east_longitude, 15);
        f.writer.end_object();
    }
    if let Some(vertical) = &extent.vertical_extent {
        f.writer.add_key("vertical_extent");
        f.writer.start_object();
        f.key_double("minimum", vertical.minimum, 15);
        f.key_double("maximum", vertical.maximum, 15);
        if !vertical.unit.has_same_name(&UnitOfMeasure::metre()) {
            f.writer.add_key("unit");
            write_unit(f, &vertical.unit);
        }
        f.writer.end_object();
    }
    if let Some(temporal) = &extent.temporal_extent {
        f.writer.add_key("temporal_extent");
        f.writer.start_object();
        f.key_string("start", &temporal.start);
        f.key_string("end", &temporal.end);
        f.writer.end_object();
    }
}

fn write_usage(
    f: &mut Formatter,
    domains: &[ObjectDomain],
    identifiers: &[Identifier],
    remarks: &str,
) {
    if f.output_usage() {
        match domains {
            [] => {}
            [domain] => write_domain(f, domain),
            _ => {
                f.writer.add_key("usages");
                f.array(|f| {
                    for domain in domains {
                        f.writer.start_object();
                        write_domain(f, domain);
                        f.writer.end_object();
                    }
                });
            }
        }
    }
    if f.output_id() {
        write_ids(f, identifiers);
    }
    if !remarks.is_empty() {
        f.key_string("remarks", remarks);
    }
}

fn write_unit(f: &mut Formatter, unit: &UnitOfMeasure) {
    f.object(None, !unit.code_space.is_empty(), |f| {
        let type_name = match unit.unit_type {
            UnitType::Linear => "LinearUnit",
            UnitType::Angular => "AngularUnit",
            UnitType::Scale => "ScaleUnit",
            UnitType::Time => "TimeUnit",
            UnitType::Parametric => "ParametricUnit",
            UnitType::Unknown | UnitType::None => "Unit",
        };
        f.key_string("type", type_name);
        f.key_string("name", &unit.name);
        f.key_double("conversion_factor", unit.conversion_to_si, 15);
        if !unit.code_space.is_empty() && f.output_id() {
            f.writer.add_key("id");
            f.object(None, false, |f| {
                f.key_string("authority", &unit.code_space);
                f.writer.add_key("code");
                match leading_integer(&unit.code) {
                    Some(code) => f.writer.add_integer(i64::from(code)),
                    None => f.writer.add_string(&unit.code),
                }
            });
        }
    });
}

fn write_value_in_unit(
    f: &mut Formatter,
    key: &str,
    measure: &Measure,
    implicit_unit: &UnitOfMeasure,
) {
    if measure.unit.has_same_name(implicit_unit) {
        f.key_double(key, measure.value, 15);
        return;
    }
    f.writer.add_key(key);
    f.object(None, false, |f| {
        f.key_double("value", measure.value, 15);
        f.writer.add_key("unit");
        write_unit(f, &measure.unit);
    });
}

fn write_ellipsoid(f: &mut Formatter, ellipsoid: &Ellipsoid) {
    f.object(Some("Ellipsoid"), !ellipsoid.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&ellipsoid.name);
        let metre = UnitOfMeasure::metre();
        let semi_major_key = if ellipsoid.is_sphere() {
            "radius"
        } else {
            "semi_major_axis"
        };
        write_value_in_unit(f, semi_major_key, &ellipsoid.semi_major_axis, &metre);
        if !ellipsoid.is_sphere() {
            match &ellipsoid.shape {
                EllipsoidShape::InverseFlattening(inverse_flattening) => {
                    f.key_double("inverse_flattening", *inverse_flattening, 15);
                }
                EllipsoidShape::SemiMinorAxis(semi_minor_axis) => {
                    write_value_in_unit(f, "semi_minor_axis", semi_minor_axis, &metre);
                }
                EllipsoidShape::Sphere => {}
            }
        }
        if f.output_id() {
            write_ids(f, &ellipsoid.identifiers);
        }
    });
}

fn write_prime_meridian(f: &mut Formatter, prime_meridian: &PrimeMeridian) {
    f.object(
        Some("PrimeMeridian"),
        !prime_meridian.identifiers.is_empty(),
        |f| {
            f.key_string("name", &prime_meridian.name);
            write_value_in_unit(
                f,
                "longitude",
                &prime_meridian.longitude,
                &UnitOfMeasure::degree(),
            );
            if f.output_id() {
                write_ids(f, &prime_meridian.identifiers);
            }
        },
    );
}

pub(crate) fn rounded_epoch_in_decimal_year(year: f64) -> f64 {
    // PROJ rounds away the error of a year to second to year round trip
    if (1000.0 * year - (1000.0 * year).round()).abs() <= 1e-3 {
        return (1000.0 * year).round() / 1000.0;
    }
    year
}

fn write_anchor_and_epochs(
    f: &mut Formatter,
    anchor: Option<&str>,
    anchor_epoch: Option<f64>,
    dynamic: Option<&DynamicFrame>,
) {
    // Datum::Private::exportAnchorDefinition and exportAnchorEpoch, then the frame reference epoch
    if let Some(anchor) = anchor {
        f.key_string("anchor", anchor);
    }
    if let Some(anchor_epoch) = anchor_epoch {
        f.key_double(
            "anchor_epoch",
            rounded_epoch_in_decimal_year(anchor_epoch),
            DEFAULT_PRECISION,
        );
    }
    if let Some(dynamic) = dynamic {
        f.key_double(
            "frame_reference_epoch",
            dynamic.frame_reference_epoch,
            DEFAULT_PRECISION,
        );
    }
}

fn write_reference_frame(f: &mut Formatter, frame: &GeodeticReferenceFrame) {
    let object_type = if frame.dynamic.is_some() {
        "DynamicGeodeticReferenceFrame"
    } else {
        "GeodeticReferenceFrame"
    };
    f.object(Some(object_type), !frame.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&frame.name);
        write_anchor_and_epochs(
            f,
            frame.anchor.as_deref(),
            frame.anchor_epoch,
            frame.dynamic.as_ref(),
        );
        f.writer.add_key("ellipsoid");
        f.omit_type_in_immediate_child = true;
        write_ellipsoid(f, &frame.ellipsoid);
        if frame.prime_meridian.name != "Greenwich" {
            f.writer.add_key("prime_meridian");
            f.omit_type_in_immediate_child = true;
            write_prime_meridian(f, &frame.prime_meridian);
        }
        write_usage(f, &frame.domains, &frame.identifiers, &frame.remarks);
    });
}

fn write_ensemble<Member: EnsembleMember>(
    f: &mut Formatter,
    ensemble: &DatumEnsemble<Member>,
    ellipsoid: Option<&Ellipsoid>,
) {
    // DatumEnsemble::_exportToJSON, which writes the ellipsoid of geodetic members only
    f.object(
        Some("DatumEnsemble"),
        !ensemble.identifiers.is_empty(),
        |f| {
            f.name_or_unnamed(&ensemble.name);
            f.writer.add_key("members");
            f.array(|f| {
                for member in &ensemble.members {
                    f.writer.start_object();
                    f.name_or_unnamed(member.name());
                    write_ids(f, member.identifiers());
                    f.writer.end_object();
                }
            });
            if let Some(ellipsoid) = ellipsoid {
                f.writer.add_key("ellipsoid");
                f.omit_type_in_immediate_child = true;
                write_ellipsoid(f, ellipsoid);
            }
            f.key_string("accuracy", &ensemble.accuracy);
            write_ids(f, &ensemble.identifiers);
        },
    );
}

fn write_meridian(f: &mut Formatter, meridian: &Meridian) {
    f.object(Some("Meridian"), false, |f| {
        write_value_in_unit(
            f,
            "longitude",
            &meridian.longitude,
            &UnitOfMeasure::degree(),
        );
    });
}

fn write_axis(f: &mut Formatter, axis: &CoordinateSystemAxis) {
    f.object(Some("Axis"), !axis.identifiers.is_empty(), |f| {
        f.key_string("name", &axis.name);
        f.key_string("abbreviation", &axis.abbreviation);
        f.key_string("direction", axis.direction.as_str());
        if let Some(meridian) = &axis.meridian {
            f.writer.add_key("meridian");
            f.omit_type_in_immediate_child = true;
            write_meridian(f, meridian);
        }
        let unit = &axis.unit;
        if unit.has_same_name(&UnitOfMeasure::metre())
            || unit.has_same_name(&UnitOfMeasure::degree())
        {
            f.key_string("unit", &unit.name);
        } else if unit.unit_type != UnitType::None {
            f.writer.add_key("unit");
            write_unit(f, unit);
        }
        if let Some(minimum) = axis.minimum_value {
            f.key_double("minimum_value", minimum, DEFAULT_PRECISION);
        }
        if let Some(maximum) = axis.maximum_value {
            f.key_double("maximum_value", maximum, DEFAULT_PRECISION);
        }
        if let (Some(_), Some(_), Some(range_meaning)) =
            (axis.minimum_value, axis.maximum_value, axis.range_meaning)
        {
            f.key_string("range_meaning", range_meaning.as_str());
        }
        if f.output_id() {
            write_ids(f, &axis.identifiers);
        }
    });
}

fn write_coordinate_system(
    f: &mut Formatter,
    subtype: &str,
    identifiers: &[Identifier],
    axes: &[CoordinateSystemAxis],
) {
    // CoordinateSystem::_exportToJSON
    f.object(Some("CoordinateSystem"), !identifiers.is_empty(), |f| {
        f.key_string("subtype", subtype);
        f.writer.add_key("axis");
        f.array(|f| {
            for axis in axes {
                f.omit_type_in_immediate_child = true;
                write_axis(f, axis);
            }
        });
        if f.output_id() {
            write_ids(f, identifiers);
        }
    });
}

struct GeodeticCrsParts<'a> {
    object_type: &'a str,
    name: &'a str,
    identifiers: &'a [Identifier],
    remarks: &'a str,
    domains: &'a [ObjectDomain],
    datum: &'a GeodeticDatum,
    coordinate_system_subtype: &'a str,
    coordinate_system_identifiers: &'a [Identifier],
    axes: &'a [CoordinateSystemAxis],
}

fn write_geodetic_crs_parts(f: &mut Formatter, crs: &GeodeticCrsParts) {
    f.object(Some(crs.object_type), !crs.identifiers.is_empty(), |f| {
        f.name_or_unnamed(crs.name);
        match crs.datum {
            GeodeticDatum::ReferenceFrame(frame) => {
                f.writer.add_key("datum");
                write_reference_frame(f, frame);
            }
            GeodeticDatum::Ensemble(ensemble) => {
                f.writer.add_key("datum_ensemble");
                f.omit_type_in_immediate_child = true;
                write_ensemble(f, ensemble, Some(&ensemble.members[0].ellipsoid));
            }
        }
        f.writer.add_key("coordinate_system");
        f.omit_type_in_immediate_child = true;
        write_coordinate_system(
            f,
            crs.coordinate_system_subtype,
            crs.coordinate_system_identifiers,
            crs.axes,
        );
        if let GeodeticDatum::ReferenceFrame(frame) = crs.datum {
            write_deformation_model(f, frame.dynamic.as_ref());
        }
        write_usage(f, crs.domains, crs.identifiers, crs.remarks);
    });
}

fn write_deformation_model(f: &mut Formatter, dynamic: Option<&DynamicFrame>) {
    let deformation_model = dynamic.and_then(|dynamic| dynamic.deformation_model_name.as_deref());
    if let Some(deformation_model) = deformation_model {
        f.writer.add_key("deformation_models");
        f.array(|f| {
            f.object(None, false, |f| f.key_string("name", deformation_model));
        });
    }
}

fn write_geographic_crs(f: &mut Formatter, crs: &GeographicCrs) {
    write_geodetic_crs_parts(
        f,
        &GeodeticCrsParts {
            object_type: "GeographicCRS",
            name: &crs.name,
            identifiers: &crs.identifiers,
            remarks: &crs.remarks,
            domains: &crs.domains,
            datum: &crs.datum,
            coordinate_system_subtype: "ellipsoidal",
            coordinate_system_identifiers: &crs.coordinate_system.identifiers,
            axes: &crs.coordinate_system.axes,
        },
    );
}

fn write_geodetic_crs(f: &mut Formatter, crs: &GeodeticCrs) {
    write_geodetic_crs_parts(
        f,
        &GeodeticCrsParts {
            object_type: "GeodeticCRS",
            name: &crs.name,
            identifiers: &crs.identifiers,
            remarks: &crs.remarks,
            domains: &crs.domains,
            datum: &crs.datum,
            coordinate_system_subtype: crs.coordinate_system.wkt2_type(),
            coordinate_system_identifiers: crs.coordinate_system.identifiers(),
            axes: crs.coordinate_system.axes(),
        },
    );
}

fn write_method(f: &mut Formatter, method: &OperationMethod) {
    f.object(
        Some("OperationMethod"),
        !method.identifiers.is_empty(),
        |f| {
            f.key_string("name", &method.name);
            if f.output_id() {
                write_ids(f, &method.identifiers);
            }
        },
    );
}

fn write_parameter_value(f: &mut Formatter, parameter_value: &OperationParameterValue) {
    let parameter = &parameter_value.parameter;
    f.object(
        Some("ParameterValue"),
        !parameter.identifiers.is_empty(),
        |f| {
            f.key_string("name", &parameter.name);
            match &parameter_value.value {
                ParameterValue::Measure(measure) => {
                    f.key_double("value", measure.value, 15);
                    f.writer.add_key("unit");
                    let unit = &measure.unit;
                    let unit_has_short_name = unit.has_same_name(&UnitOfMeasure::metre())
                        || unit.has_same_name(&UnitOfMeasure::degree())
                        || unit.has_same_name(&UnitOfMeasure::scale_unity());
                    if unit_has_short_name {
                        f.writer.add_string(&unit.name);
                    } else {
                        write_unit(f, unit);
                    }
                }
                ParameterValue::Filename(filename) => f.key_string("value", filename),
                // proj 9.9.0's OperationParameterValue::_exportToJSON writes no value for a string
                ParameterValue::Text(_) => {}
                ParameterValue::Integer(value) => {
                    f.writer.add_key("value");
                    f.writer.add_integer(i64::from(*value));
                }
            }
            if f.output_id() {
                write_ids(f, &parameter.identifiers);
            }
        },
    );
}

fn write_parameter_values(f: &mut Formatter, parameter_values: &[OperationParameterValue]) {
    f.writer.add_key("parameters");
    f.array(|f| {
        for parameter_value in parameter_values {
            f.allow_id_in_immediate_child = true;
            f.omit_type_in_immediate_child = true;
            write_parameter_value(f, parameter_value);
        }
    });
}

fn write_conversion(f: &mut Formatter, conversion: &Conversion) {
    f.object(
        Some("Conversion"),
        !conversion.identifiers.is_empty(),
        |f| {
            f.name_or_unnamed(&conversion.name);
            f.writer.add_key("method");
            f.omit_type_in_immediate_child = true;
            f.allow_id_in_immediate_child = true;
            write_method(f, &conversion.method);
            let interpolation_parameter = interpolation_crs_parameter(
                &conversion.method,
                &conversion.parameter_values,
                conversion.interpolation_crs.as_deref(),
            );
            let parameter_values: Vec<OperationParameterValue> = conversion
                .parameter_values
                .iter()
                .cloned()
                .chain(interpolation_parameter)
                .collect();
            if !conversion.parameter_values.is_empty() || conversion.interpolation_crs.is_some() {
                write_parameter_values(f, &parameter_values);
            }
            if f.output_id() {
                write_ids(f, &conversion.identifiers);
            }
        },
    );
}

fn write_projected_crs(f: &mut Formatter, crs: &ProjectedCrs) {
    f.object(Some("ProjectedCRS"), !crs.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&crs.name);
        f.writer.add_key("base_crs");
        f.allow_id_in_immediate_child = true;
        write_geodetic_base_crs(f, &crs.base_crs);
        f.writer.add_key("conversion");
        f.omit_type_in_immediate_child = true;
        write_conversion(f, &crs.conversion);
        f.writer.add_key("coordinate_system");
        f.omit_type_in_immediate_child = true;
        write_coordinate_system(
            f,
            "Cartesian",
            &crs.coordinate_system.identifiers,
            &crs.coordinate_system.axes,
        );
        write_usage(f, &crs.domains, &crs.identifiers, &crs.remarks);
    });
}

fn write_abridged_transformation(
    f: &mut Formatter,
    transformation: &Transformation,
    write_source_crs: bool,
) {
    let transformation = transformation.as_written();
    f.object(
        Some("AbridgedTransformation"),
        !transformation.identifiers.is_empty(),
        |f| {
            f.name_or_unnamed(&transformation.name);
            if write_source_crs {
                f.writer.add_key("source_crs");
                f.allow_id_in_immediate_child = true;
                write_crs(f, &transformation.source_crs);
            }
            f.writer.add_key("method");
            f.omit_type_in_immediate_child = true;
            f.allow_id_in_immediate_child = true;
            write_method(f, &transformation.method);
            write_parameter_values(f, &transformation.parameter_values);
            if f.output_id() {
                write_ids(f, &transformation.identifiers);
            }
        },
    );
}

fn write_bound_crs(f: &mut Formatter, crs: &BoundCrs) {
    f.object(Some("BoundCRS"), false, |f| {
        if !crs.name.is_empty() && crs.name != crs.source_crs.name() {
            f.key_string("name", &crs.name);
        }
        f.writer.add_key("source_crs");
        write_crs(f, &crs.source_crs);
        f.writer.add_key("target_crs");
        write_crs(f, &crs.target_crs);
        f.writer.add_key("transformation");
        f.omit_type_in_immediate_child = true;
        // PROJ writes the transformation's source CRS only where it differs from the BoundCRS source
        let transformation_source = &*crs.transformation.source_crs;
        let source_differs = !crs.source_crs.is_equivalent_to(transformation_source, Criterion::Equivalent);
        let projected_base_differs = match (&*crs.source_crs, &*crs.target_crs) {
            (Crs::Projected(projected), Crs::Geographic(_)) => !matches!(
                transformation_source,
                Crs::Geographic(source) if projected.base_crs.as_geographic().is_some_and(|base| base.is_equivalent_to(source, Criterion::Equivalent))
            ),
            (Crs::Projected(_), _) => false,
            _ => true,
        };
        write_abridged_transformation(f, &crs.transformation, source_differs && projected_base_differs);
        write_usage(f, &crs.domains, &crs.identifiers, &crs.remarks);
    });
}

fn write_vertical_reference_frame(f: &mut Formatter, frame: &VerticalReferenceFrame) {
    // VerticalReferenceFrame::_exportToJSON
    let object_type = if frame.dynamic.is_some() {
        "DynamicVerticalReferenceFrame"
    } else {
        "VerticalReferenceFrame"
    };
    f.object(Some(object_type), !frame.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&frame.name);
        write_anchor_and_epochs(
            f,
            frame.anchor.as_deref(),
            frame.anchor_epoch,
            frame.dynamic.as_ref(),
        );
        write_usage(f, &frame.domains, &frame.identifiers, &frame.remarks);
    });
}

fn write_geoid_model(f: &mut Formatter, model: &GeoidModel) {
    // the geoidModelExport lambda of VerticalCRS::_exportToJSON
    f.object(None, false, |f| {
        f.key_string("name", &model.name);
        if let (true, Some(interpolation_crs)) =
            (model.identifiers.is_empty(), &model.interpolation_crs)
        {
            f.writer.add_key("interpolation_crs");
            write_crs(f, interpolation_crs);
        }
        write_ids(f, &model.identifiers);
    });
}

fn write_vertical_crs(f: &mut Formatter, crs: &VerticalCrs) {
    // VerticalCRS::_exportToJSON
    f.object(Some("VerticalCRS"), !crs.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&crs.name);
        match &crs.datum {
            VerticalDatum::ReferenceFrame(frame) => {
                f.writer.add_key("datum");
                write_vertical_reference_frame(f, frame);
            }
            VerticalDatum::Ensemble(ensemble) => {
                f.writer.add_key("datum_ensemble");
                f.omit_type_in_immediate_child = true;
                write_ensemble(f, ensemble, None);
            }
        }
        f.writer.add_key("coordinate_system");
        f.omit_type_in_immediate_child = true;
        write_coordinate_system(
            f,
            "vertical",
            &crs.coordinate_system.identifiers,
            &crs.coordinate_system.axes,
        );
        match crs.geoid_models.as_slice() {
            [] => {}
            [model] => {
                f.writer.add_key("geoid_model");
                write_geoid_model(f, model);
            }
            models => {
                f.writer.add_key("geoid_models");
                f.array(|f| {
                    for model in models {
                        write_geoid_model(f, model);
                    }
                });
            }
        }
        if let VerticalDatum::ReferenceFrame(frame) = &crs.datum {
            write_deformation_model(f, frame.dynamic.as_ref());
        }
        write_usage(f, &crs.domains, &crs.identifiers, &crs.remarks);
    });
}

fn write_compound_crs(f: &mut Formatter, crs: &CompoundCrs) {
    // CompoundCRS::_exportToJSON
    f.object(Some("CompoundCRS"), !crs.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&crs.name);
        f.writer.add_key("components");
        f.array(|f| {
            for component in &crs.components {
                write_crs(f, component);
            }
        });
        write_usage(f, &crs.domains, &crs.identifiers, &crs.remarks);
    });
}

fn write_engineering_datum(f: &mut Formatter, datum: &EngineeringDatum) {
    // EngineeringDatum::_exportToJSON, which writes an empty name as it is
    f.object(
        Some("EngineeringDatum"),
        !datum.identifiers.is_empty(),
        |f| {
            f.key_string("name", &datum.name);
            if let Some(anchor) = &datum.anchor {
                f.key_string("anchor", anchor);
            }
            write_usage(f, &datum.domains, &datum.identifiers, &datum.remarks);
        },
    );
}

fn write_temporal_datum(f: &mut Formatter, datum: &TemporalDatum) {
    // TemporalDatum::_exportToJSON
    f.object(Some("TemporalDatum"), !datum.identifiers.is_empty(), |f| {
        f.key_string("name", &datum.name);
        f.key_string("calendar", &datum.calendar);
        if let Some(origin) = &datum.temporal_origin {
            f.key_string("time_origin", origin);
        }
        write_usage(f, &datum.domains, &datum.identifiers, &datum.remarks);
    });
}

fn write_parametric_datum(f: &mut Formatter, datum: &ParametricDatum) {
    // ParametricDatum::_exportToJSON
    f.object(
        Some("ParametricDatum"),
        !datum.identifiers.is_empty(),
        |f| {
            f.key_string("name", &datum.name);
            if let Some(anchor) = &datum.anchor {
                f.key_string("anchor", anchor);
            }
            write_usage(f, &datum.domains, &datum.identifiers, &datum.remarks);
        },
    );
}

struct SingleCrsSchema<Datum> {
    object_type: &'static str,
    derived_object_type: &'static str,
    write_datum: fn(&mut Formatter, &Datum),
}

const ENGINEERING_CRS: SingleCrsSchema<EngineeringDatum> = SingleCrsSchema {
    object_type: "EngineeringCRS",
    derived_object_type: "DerivedEngineeringCRS",
    write_datum: write_engineering_datum,
};

const TEMPORAL_CRS: SingleCrsSchema<TemporalDatum> = SingleCrsSchema {
    object_type: "TemporalCRS",
    derived_object_type: "DerivedTemporalCRS",
    write_datum: write_temporal_datum,
};

const PARAMETRIC_CRS: SingleCrsSchema<ParametricDatum> = SingleCrsSchema {
    object_type: "ParametricCRS",
    derived_object_type: "DerivedParametricCRS",
    write_datum: write_parametric_datum,
};

fn write_single_crs<Datum, Cs: Clone + Into<CoordinateSystem>>(
    f: &mut Formatter,
    crs: &SingleCrs<Datum, Cs>,
    schema: &SingleCrsSchema<Datum>,
) {
    // EngineeringCRS::_exportToJSON, TemporalCRS::_exportToJSON and ParametricCRS::_exportToJSON
    let coordinate_system: CoordinateSystem = crs.coordinate_system.clone().into();
    f.object(Some(schema.object_type), !crs.identifiers.is_empty(), |f| {
        f.name_or_unnamed(&crs.name);
        f.writer.add_key("datum");
        f.omit_type_in_immediate_child = true;
        (schema.write_datum)(f, &crs.datum);
        f.writer.add_key("coordinate_system");
        f.omit_type_in_immediate_child = true;
        write_coordinate_system(
            f,
            coordinate_system.wkt2_type(),
            coordinate_system.identifiers(),
            coordinate_system.axes(),
        );
        write_usage(f, &crs.domains, &crs.identifiers, &crs.remarks);
    });
}

fn write_derived_single_crs<Datum, Cs: Clone + Into<CoordinateSystem>>(
    f: &mut Formatter,
    crs: &DerivedSingleCrs<Datum, Cs>,
    schema: &SingleCrsSchema<Datum>,
) {
    let coordinate_system: CoordinateSystem = crs.coordinate_system.clone().into();
    write_derived_crs(
        f,
        &DerivedCrsParts {
            object_type: schema.derived_object_type,
            name: &crs.name,
            identifiers: &crs.identifiers,
            remarks: &crs.remarks,
            domains: &crs.domains,
            deriving_conversion: &crs.deriving_conversion,
            coordinate_system_subtype: coordinate_system.wkt2_type(),
            coordinate_system_identifiers: coordinate_system.identifiers(),
            axes: coordinate_system.axes(),
        },
        |f| match &*crs.base_crs {
            DerivedSingleBaseCrs::Single(base) => write_single_crs(f, base, schema),
            DerivedSingleBaseCrs::Derived(base) => write_derived_single_crs(f, base, schema),
        },
    );
}

struct DerivedCrsParts<'a> {
    object_type: &'a str,
    name: &'a str,
    identifiers: &'a [Identifier],
    remarks: &'a str,
    domains: &'a [ObjectDomain],
    deriving_conversion: &'a Conversion,
    coordinate_system_subtype: &'a str,
    coordinate_system_identifiers: &'a [Identifier],
    axes: &'a [CoordinateSystemAxis],
}

fn write_derived_crs(
    f: &mut Formatter,
    crs: &DerivedCrsParts,
    write_base_crs: impl FnOnce(&mut Formatter),
) {
    // DerivedCRS::_exportToJSON
    f.object(Some(crs.object_type), !crs.identifiers.is_empty(), |f| {
        f.name_or_unnamed(crs.name);
        f.writer.add_key("base_crs");
        write_base_crs(f);
        f.writer.add_key("conversion");
        f.omit_type_in_immediate_child = true;
        write_conversion(f, crs.deriving_conversion);
        f.writer.add_key("coordinate_system");
        f.omit_type_in_immediate_child = true;
        write_coordinate_system(
            f,
            crs.coordinate_system_subtype,
            crs.coordinate_system_identifiers,
            crs.axes,
        );
        write_usage(f, crs.domains, crs.identifiers, crs.remarks);
    });
}

fn write_geodetic_base_crs(f: &mut Formatter, crs: &GeodeticBaseCrs) {
    match crs {
        GeodeticBaseCrs::Geographic(crs) => write_geographic_crs(f, crs),
        GeodeticBaseCrs::Geodetic(crs) => write_geodetic_crs(f, crs),
    }
}

fn write_derived_geographic_crs(f: &mut Formatter, crs: &DerivedGeographicCrs) {
    write_derived_crs(
        f,
        &DerivedCrsParts {
            object_type: "DerivedGeographicCRS",
            name: &crs.name,
            identifiers: &crs.identifiers,
            remarks: &crs.remarks,
            domains: &crs.domains,
            deriving_conversion: &crs.deriving_conversion,
            coordinate_system_subtype: "ellipsoidal",
            coordinate_system_identifiers: &crs.coordinate_system.identifiers,
            axes: &crs.coordinate_system.axes,
        },
        |f| write_derived_geodetic_base_crs(f, &crs.base_crs),
    );
}

fn write_derived_geodetic_crs(f: &mut Formatter, crs: &DerivedGeodeticCrs) {
    write_derived_crs(
        f,
        &DerivedCrsParts {
            object_type: "DerivedGeodeticCRS",
            name: &crs.name,
            identifiers: &crs.identifiers,
            remarks: &crs.remarks,
            domains: &crs.domains,
            deriving_conversion: &crs.deriving_conversion,
            coordinate_system_subtype: crs.coordinate_system.wkt2_type(),
            coordinate_system_identifiers: crs.coordinate_system.identifiers(),
            axes: crs.coordinate_system.axes(),
        },
        |f| write_derived_geodetic_base_crs(f, &crs.base_crs),
    );
}

fn write_derived_geodetic_base_crs(f: &mut Formatter, crs: &DerivedGeodeticBaseCrs) {
    match crs {
        DerivedGeodeticBaseCrs::Geographic(crs) => write_geographic_crs(f, crs),
        DerivedGeodeticBaseCrs::Geodetic(crs) => write_geodetic_crs(f, crs),
        DerivedGeodeticBaseCrs::DerivedGeographic(crs) => write_derived_geographic_crs(f, crs),
        DerivedGeodeticBaseCrs::DerivedGeodetic(crs) => write_derived_geodetic_crs(f, crs),
    }
}

fn write_crs(f: &mut Formatter, crs: &Crs) {
    match crs {
        Crs::Geographic(crs) => write_geographic_crs(f, crs),
        Crs::Geodetic(crs) => write_geodetic_crs(f, crs),
        Crs::Projected(crs) => write_projected_crs(f, crs),
        Crs::Bound(crs) => write_bound_crs(f, crs),
        Crs::Vertical(crs) => write_vertical_crs(f, crs),
        Crs::Compound(crs) => write_compound_crs(f, crs),
        Crs::Engineering(crs) => write_single_crs(f, crs, &ENGINEERING_CRS),
        Crs::Temporal(crs) => write_single_crs(f, crs, &TEMPORAL_CRS),
        Crs::Parametric(crs) => write_single_crs(f, crs, &PARAMETRIC_CRS),
        Crs::DerivedEngineering(crs) => write_derived_single_crs(f, crs, &ENGINEERING_CRS),
        Crs::DerivedTemporal(crs) => write_derived_single_crs(f, crs, &TEMPORAL_CRS),
        Crs::DerivedParametric(crs) => write_derived_single_crs(f, crs, &PARAMETRIC_CRS),
        Crs::DerivedProjected(crs) => write_derived_crs(
            f,
            &DerivedCrsParts {
                object_type: "DerivedProjectedCRS",
                name: &crs.name,
                identifiers: &crs.identifiers,
                remarks: &crs.remarks,
                domains: &crs.domains,
                deriving_conversion: &crs.deriving_conversion,
                coordinate_system_subtype: crs.coordinate_system.wkt2_type(),
                coordinate_system_identifiers: crs.coordinate_system.identifiers(),
                axes: crs.coordinate_system.axes(),
            },
            |f| write_projected_crs(f, &crs.base_crs),
        ),
        Crs::DerivedGeographic(crs) => write_derived_geographic_crs(f, crs),
        Crs::DerivedGeodetic(crs) => write_derived_geodetic_crs(f, crs),
        Crs::DerivedVertical(crs) => write_derived_crs(
            f,
            &DerivedCrsParts {
                object_type: "DerivedVerticalCRS",
                name: &crs.name,
                identifiers: &crs.identifiers,
                remarks: &crs.remarks,
                domains: &crs.domains,
                deriving_conversion: &crs.deriving_conversion,
                coordinate_system_subtype: "vertical",
                coordinate_system_identifiers: &crs.coordinate_system.identifiers,
                axes: &crs.coordinate_system.axes,
            },
            |f| write_vertical_crs(f, &crs.base_crs),
        ),
    }
}

impl CoordinateOperation {
    pub fn to_projjson(&self) -> Result<String, Error> {
        let mut formatter = Formatter::new();
        write_coordinate_operation(&mut formatter, self)?;
        Ok(formatter.writer.into_string())
    }
}

fn write_coordinate_operation(
    f: &mut Formatter,
    operation: &CoordinateOperation,
) -> Result<(), Error> {
    match operation {
        CoordinateOperation::Conversion { conversion, .. } => write_conversion(f, conversion),
        CoordinateOperation::Transformation(transformation) => {
            write_transformation(f, transformation)
        }
        CoordinateOperation::PointMotion(operation) => write_point_motion_operation(f, operation),
        CoordinateOperation::Concatenated(operation) => {
            return write_concatenated_operation(f, operation);
        }
        CoordinateOperation::ProjBased(_) => {
            // projbasedoperation.cpp PROJBasedOperation::create names the method after the PROJ string a fresh PROJStringFormatter writes for the steps
            let method_name = format!(
                "PROJ-based operation method (approximate): {}",
                proj_string_text(operation)?
            );
            write_proj_based_operation(f, operation, method_name);
        }
        CoordinateOperation::ProjString(proj_string) => {
            write_proj_based_operation(f, operation, proj_string.method_name());
        }
    }
    Ok(())
}

fn write_proj_based_operation(
    f: &mut Formatter,
    operation: &CoordinateOperation,
    method_name: String,
) {
    // projbasedoperation.cpp PROJBasedOperation::_exportToJSON writes no interpolation crs, accuracy, usage or identifier
    f.object(
        Some("Transformation"),
        !operation.identifiers().is_empty(),
        |f| {
            f.name_or_unnamed(operation.name());
            write_operation_crs(f, "source_crs", operation.source_crs());
            write_operation_crs(f, "target_crs", operation.target_crs());
            write_operation_method(
                f,
                &OperationMethod {
                    name: method_name,
                    approximate_transverse_mercator: false,
                    identifiers: Vec::new(),
                },
            );
            write_parameter_values(f, &[]);
        },
    );
}

fn write_accuracy(f: &mut Formatter, accuracies: &[String]) {
    if let Some(accuracy) = accuracies.first() {
        f.key_string("accuracy", accuracy);
    }
}

fn write_operation_crs(f: &mut Formatter, key: &str, crs: &Crs) {
    f.writer.add_key(key);
    f.allow_id_in_immediate_child = true;
    write_crs(f, crs);
}

fn write_operation_method(f: &mut Formatter, method: &OperationMethod) {
    f.writer.add_key("method");
    f.omit_type_in_immediate_child = true;
    f.allow_id_in_immediate_child = true;
    write_method(f, method);
}

fn write_transformation(f: &mut Formatter, transformation: &Transformation) {
    let transformation = transformation.as_written();
    f.object(
        Some("Transformation"),
        !transformation.identifiers.is_empty(),
        |f| {
            f.name_or_unnamed(&transformation.name);
            write_operation_crs(f, "source_crs", &transformation.source_crs);
            write_operation_crs(f, "target_crs", &transformation.target_crs);
            if let Some(interpolation_crs) = &transformation.interpolation_crs {
                write_operation_crs(f, "interpolation_crs", interpolation_crs);
            }
            write_operation_method(f, &transformation.method);
            write_parameter_values(f, &transformation.parameter_values);
            write_accuracy(f, &transformation.accuracies);
            write_usage(
                f,
                &transformation.domains,
                &transformation.identifiers,
                &transformation.remarks,
            );
        },
    );
}

fn write_point_motion_operation(f: &mut Formatter, operation: &PointMotionOperation) {
    f.object(
        Some("PointMotionOperation"),
        !operation.identifiers.is_empty(),
        |f| {
            f.name_or_unnamed(&operation.name);
            write_operation_crs(f, "source_crs", &operation.crs);
            write_operation_method(f, &operation.method);
            write_parameter_values(f, &operation.parameter_values);
            write_accuracy(f, &operation.accuracies);
            write_usage(
                f,
                &operation.domains,
                &operation.identifiers,
                &operation.remarks,
            );
        },
    );
}

fn write_concatenated_operation(
    f: &mut Formatter,
    operation: &ConcatenatedOperation,
) -> Result<(), Error> {
    let mut written = Ok(());
    f.object(
        Some("ConcatenatedOperation"),
        !operation.identifiers.is_empty(),
        |f| {
            f.name_or_unnamed(&operation.name);
            write_operation_crs(f, "source_crs", &operation.source_crs);
            write_operation_crs(f, "target_crs", &operation.target_crs);
            f.writer.add_key("steps");
            f.array(|f| {
                for step in &operation.steps {
                    f.allow_id_in_immediate_child = true;
                    written = write_coordinate_operation(f, step);
                    if written.is_err() {
                        return;
                    }
                }
            });
            write_accuracy(f, &operation.accuracies);
            write_usage(
                f,
                &operation.domains,
                &operation.identifiers,
                &operation.remarks,
            );
        },
    );
    written
}
