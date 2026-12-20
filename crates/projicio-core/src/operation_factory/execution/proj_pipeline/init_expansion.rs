// adapted from PROJ src/init.cpp (get_init) (MIT), see LICENSES/PROJ-MIT.txt

use super::{NotExecutable, refused_with, unported};
use crate::iso19111::crs_proj_string::crs_proj4_definition;
use crate::iso19111::proj_init::{Proj4InitRules, init_file_section, registry_crs};
use crate::iso19111::proj_pipeline::PipelineStep;
use crate::{Error, ProjErrorCode};

pub(super) fn init_expansion(
    step: &PipelineStep,
    init: &str,
    rules: Proj4InitRules,
) -> Result<String, NotExecutable> {
    // init.cpp pj_init_ctx_with_allow_init_epsg refuses a step whose +init= it cannot expand with this error code
    let cannot_expand =
        |reason: &str| refused_with(step, ProjErrorCode::InvalidOpWrongSyntax, reason);
    // init.cpp get_init expands epsg: and IGNF: from proj.db, as PROJ 9.9.0 installs no init file of those names, and only under PROJ.4 init rules
    let registry_code = init
        .strip_prefix("epsg:")
        .map(|code| ("EPSG", code))
        .or_else(|| init.strip_prefix("IGNF:").map(|code| ("IGNF", code)));
    let Some((authority, code)) = registry_code else {
        return init_file_section(init).map_err(|reason| cannot_expand(&reason));
    };
    if rules == Proj4InitRules::Disabled {
        return Err(cannot_expand(&format!("{init} expansion disallowed")));
    }
    let crs = match registry_crs(authority, code) {
        Ok(crs) => crs,
        Err(Error::NoSuchAuthorityCode { .. }) => {
            return Err(cannot_expand(&format!("crs not found: {authority}:{code}")));
        }
        Err(error) => return Err(unported(step, &format!("+init={init}: {error}"))),
    };
    crs_proj4_definition(&crs).map_err(|error| match error {
        Error::Proj { code, reason } => refused_with(step, code, &reason),
        other => unported(step, &other.to_string()),
    })
}

#[cfg(all(test, feature = "registry"))]
mod tests {
    use super::*;
    use crate::operation_factory::ProjPipeline;

    fn expansion(init: &str) -> Result<String, NotExecutable> {
        let step = PipelineStep {
            name: format!("init={init}"),
            inverted: false,
            parameters: Vec::new(),
        };
        init_expansion(&step, init, Proj4InitRules::Enabled)
    }

    #[test]
    fn geocentric_web_mercator_and_nad83_crs_expand_to_the_proj_string_proj_writes() {
        // PROJ_USE_PROJ4_INIT_RULES=YES projinfo -o PROJ -q +init=epsg:<code> prints the first two, and cct runs an +init=epsg:26915 step as the third, where projinfo adds +towgs84
        for (code, expected) in [
            (
                "4978",
                "+proj=geocent +datum=WGS84 +units=m +no_defs +type=crs",
            ),
            (
                "3857",
                "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +wktext +no_defs +type=crs",
            ),
            (
                "26915",
                "+proj=utm +zone=15 +datum=NAD83 +units=m +no_defs +type=crs",
            ),
        ] {
            assert_eq!(
                expansion(&format!("epsg:{code}")).unwrap(),
                expected,
                "EPSG:{code}"
            );
        }
    }

    #[test]
    fn ignf_crs_expand_to_the_proj_string_proj_writes() {
        // proj_create of +init=IGNF:<code> under PROJ.4 init rules, then proj_as_proj_string PJ_PROJ_4, as init.cpp get_init runs them on PROJ 9.9.0
        for (code, expected) in [
            (
                "LAMB93",
                "+proj=lcc +lat_0=46.5 +lon_0=3 +lat_1=44 +lat_2=49 +x_0=700000 +y_0=6600000 +ellps=GRS80 +units=m +no_defs +type=crs",
            ),
            (
                "NTFLAMB2E",
                "+proj=lcc +lat_1=46.8 +lat_0=46.8 +lon_0=0 +k_0=0.99987742 +x_0=600000 +y_0=2200000 +ellps=clrk80ign +pm=paris +units=m +no_defs +type=crs",
            ),
            ("RGF93G", "+proj=longlat +ellps=GRS80 +no_defs +type=crs"),
            (
                "RGF93",
                "+proj=geocent +ellps=GRS80 +units=m +no_defs +type=crs",
            ),
            (
                "NTFP",
                "+proj=longlat +ellps=clrk80ign +pm=paris +no_defs +type=crs",
            ),
            ("WGS84G", "+proj=longlat +datum=WGS84 +no_defs +type=crs"),
            (
                "RGNCUTM58S",
                "+proj=utm +zone=58 +south +ellps=intl +units=m +no_defs +type=crs",
            ),
            (
                "GEOPORTALFXX",
                "+proj=eqc +lat_ts=46.5 +lat_0=0 +lon_0=0 +x_0=0 +y_0=0 +ellps=GRS80 +units=m +no_defs +type=crs",
            ),
            (
                "TERA50STEREO",
                "+proj=stere +lat_0=-90 +lon_0=140 +k=0.960272946 +x_0=300000 +y_0=-2299363.482 +ellps=intl +units=m +no_defs +type=crs",
            ),
        ] {
            assert_eq!(
                expansion(&format!("IGNF:{code}")).unwrap(),
                expected,
                "IGNF:{code}"
            );
        }
    }

    #[test]
    fn lone_init_step_naming_no_crs_is_refused_with_proj_err_other_as_cct() {
        // PROJ_USE_PROJ4_INIT_RULES=YES proj990.sh cct prints "crs not found: IGNF:UTM20W84GUAD" and "Unknown error (code 4096)", and the same for epsg:999999
        for definition in [
            "+proj=pipeline +step +init=IGNF:UTM20W84GUAD",
            "+proj=pipeline +step +init=epsg:999999",
        ] {
            let error = ProjPipeline::new_with_proj4_init_rules(definition).err();
            assert!(
                matches!(
                    error,
                    Some(Error::Proj {
                        code: ProjErrorCode::Other,
                        ..
                    })
                ),
                "{error:?}"
            );
        }
    }

    #[test]
    fn ignf_init_step_alone_is_a_crs_that_fails_every_point() {
        // PROJ_USE_PROJ4_INIT_RULES=YES proj990.sh cct prints "Object is not a coordinate operation" at 2 49 0 0
        let crs = ProjPipeline::new_with_proj4_init_rules("+proj=pipeline +step +init=IGNF:LAMB93")
            .unwrap();
        assert!(matches!(
            crs.forward([2.0, 49.0, 0.0, f64::INFINITY]),
            Err(Error::Proj {
                code: ProjErrorCode::InvalidOpIllegalArgValue,
                ..
            })
        ));
    }

    #[test]
    fn inverse_ignf_init_step_runs_as_cct() {
        // PROJ_USE_PROJ4_INIT_RULES=YES proj990.sh cct -d 12 on each definition at 700000 6600000 0 0
        for (definition, expected) in [
            ("+proj=pipeline +step +init=IGNF:LAMB93 +inv", [3.0, 46.5]),
            (
                "+proj=pipeline +step +init=IGNF:NTFLAMB2E +inv",
                [7.244179378390, 82.603829095925],
            ),
        ] {
            let inverse = ProjPipeline::new_with_proj4_init_rules(definition).unwrap();
            let [longitude, latitude, _, _] = inverse
                .forward([700000.0, 6600000.0, 0.0, f64::INFINITY])
                .unwrap();
            assert!(
                (longitude.to_degrees() - expected[0]).abs() < 1e-9,
                "{definition}: {longitude}"
            );
            assert!(
                (latitude.to_degrees() - expected[1]).abs() < 1e-9,
                "{definition}: {latitude}"
            );
        }
    }

    const NEAR_METRES: f64 = 1e-4;

    fn projected(definition: &str) -> [f64; 3] {
        let pipeline =
            ProjPipeline::new(definition).unwrap_or_else(|error| panic!("{definition}: {error}"));
        let [x, y, z, _] = pipeline
            .forward([
                (-104.0_f64).to_radians(),
                32.0_f64.to_radians(),
                0.0,
                f64::INFINITY,
            ])
            .unwrap_or_else(|error| panic!("{definition}: {error}"));
        [x, y, z]
    }

    fn assert_projected(definition: &str, expected: [f64; 3]) {
        let actual = projected(definition);
        let close = actual
            .iter()
            .zip(&expected)
            .all(|(actual, expected)| (actual - expected).abs() <= NEAR_METRES);
        assert!(close, "{definition}: {actual:?} is not {expected:?}");
    }

    #[test]
    fn init_outside_a_pipeline_runs_the_expansion_followed_by_the_step_words() {
        // proj990.sh cct -d 9 at -104 32 0 with each definition, the +proj=merc after the expansion's +proj=tmerc being unread
        let tmerc = [196494.929015006, 110916.579922783, 0.000029365];
        assert_projected("+init=nad83:3001", tmerc);
        assert_projected("+proj=merc +init=nad83:3001", tmerc);
        assert_projected(
            "+init=nad83:3001 +units=us-ft",
            [644667.112943399, 363898.812629998, 0.000096340],
        );
    }

    #[test]
    fn init_beside_a_proj_or_before_the_first_step_expands_into_that_step() {
        // proj990.sh cct -d 9 at -104 32 0 prints the same merc point for both
        let merc = [202103.123613188, 3740330.052662643, 0.000029365];
        assert_projected("+proj=pipeline +step +proj=merc +init=nad83:3001", merc);
        assert_projected("+proj=pipeline +init=nad83:3001 +step +proj=merc", merc);
    }

    #[test]
    fn init_epsg_is_refused_without_proj4_init_rules_and_reads_the_registry_with_them() {
        // proj990.sh cct refuses both definitions with error 1025, and with PROJ_USE_PROJ4_INIT_RULES=YES runs +init=epsg:2154 +inv, printing 3 46.5 0 at 700000 6600000 0
        for definition in [
            "+init=epsg:2154",
            "+proj=pipeline +step +init=epsg:2154 +inv +step +proj=affine +s11=2",
        ] {
            assert!(
                matches!(
                    ProjPipeline::new(definition),
                    Err(Error::Proj {
                        code: ProjErrorCode::InvalidOpWrongSyntax,
                        ..
                    })
                ),
                "{definition}"
            );
        }
        let inverse = ProjPipeline::new_with_proj4_init_rules("+init=epsg:2154 +inv").unwrap();
        let [longitude, latitude, _, _] = inverse
            .forward([700000.0, 6600000.0, 0.0, f64::INFINITY])
            .unwrap();
        assert!((longitude.to_degrees() - 3.0).abs() < 1e-9, "{longitude}");
        assert!((latitude.to_degrees() - 46.5).abs() < 1e-9, "{latitude}");
    }

    #[test]
    fn init_epsg_definition_under_proj4_init_rules_is_a_crs_that_fails_every_point() {
        // PROJ_USE_PROJ4_INIT_RULES=YES proj990.sh cct +init=epsg:2154 prints "Object is not a coordinate operation" with error 1027 at 2 49 0
        let crs = ProjPipeline::new_with_proj4_init_rules("+init=epsg:2154").unwrap();
        assert!(matches!(
            crs.forward([2.0, 49.0, 0.0, f64::INFINITY]),
            Err(Error::Proj {
                code: ProjErrorCode::InvalidOpIllegalArgValue,
                ..
            })
        ));
    }
}
