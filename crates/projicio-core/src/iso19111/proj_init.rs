// adapted from PROJ src/init.cpp (get_init_string) and src/internal.cpp (pj_chomp) (MIT), see LICENSES/PROJ-MIT.txt

use super::Crs;
use super::authority_factory::create_coordinate_reference_system_of;
use crate::Error;
use crate::registry::{Authority, AuthorityCode, CrsCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proj4InitRules {
    // proj_create's default, which refuses +init=epsg: and +init=IGNF:
    Disabled,
    // proj_context_use_proj4_init_rules, under which init.cpp get_init expands +init=epsg: from proj.db
    Enabled,
}

pub(crate) fn registry_crs_init(init: &str) -> Option<(&str, &str)> {
    // io.cpp createFromPROJString matches epsg: and IGNF: in any case, where init.cpp get_init matches them exactly
    let prefix = init.get(..5)?;
    let names_registry =
        prefix.eq_ignore_ascii_case("epsg:") || prefix.eq_ignore_ascii_case("IGNF:");
    names_registry.then(|| (&init[..4], &init[5..]))
}

pub(crate) fn registry_crs(authority: &str, code: &str) -> Result<Crs, Error> {
    let crs_code = if authority.eq_ignore_ascii_case("IGNF") {
        CrsCode::Authority(AuthorityCode {
            authority: Authority::Ignf,
            code,
        })
    } else {
        CrsCode::Epsg(code.parse().map_err(|_| Error::NoSuchAuthorityCode {
            kind: "CRS",
            code: format!("{authority}:{code}"),
        })?)
    };
    create_coordinate_reference_system_of(crs_code)
}

// PROJ 9.9.0 installs these init files beside proj.db
const INIT_FILES: [(&str, &str); 10] = [
    ("CH", include_str!("../../data/proj-init/CH")),
    ("GL27", include_str!("../../data/proj-init/GL27")),
    ("ITRF2000", include_str!("../../data/proj-init/ITRF2000")),
    ("ITRF2008", include_str!("../../data/proj-init/ITRF2008")),
    ("ITRF2014", include_str!("../../data/proj-init/ITRF2014")),
    ("ITRF2020", include_str!("../../data/proj-init/ITRF2020")),
    ("nad27", include_str!("../../data/proj-init/nad27")),
    ("nad83", include_str!("../../data/proj-init/nad83")),
    (
        "other.extra",
        include_str!("../../data/proj-init/other.extra"),
    ),
    ("world", include_str!("../../data/proj-init/world")),
];

fn chomped(line: &str) -> &str {
    // internal.cpp pj_chomp drops a '#' comment, then whitespace and ';' at either end
    let uncommented = line.split_once('#').map_or(line, |(before, _)| before);
    uncommented.trim_matches(|character: char| character.is_ascii_whitespace() || character == ';')
}

pub(crate) fn init_file_section(init: &str) -> Result<String, String> {
    // init.cpp get_init_string splits the file name from the section at the last colon
    let (file_name, section) = init
        .rsplit_once(':')
        .ok_or_else(|| "Missing colon in +init".to_string())?;
    let (_, text) = INIT_FILES
        .iter()
        .find(|(name, _)| *name == file_name)
        .ok_or_else(|| format!("Cannot open {file_name}"))?;
    let mut lines = text.lines().map(chomped);
    // a section starts at a line beginning with <section>, and runs to the next '<'
    let header = format!("<{section}>");
    let first_line = lines
        .find_map(|line| line.strip_prefix(header.as_str()))
        .ok_or_else(|| format!("Invalid content for {file_name}"))?;
    let mut definition = first_line.to_string();
    loop {
        if let Some(end) = definition.find('<') {
            definition.truncate(end);
            return Ok(definition);
        }
        let Some(line) = lines.next() else {
            return Ok(definition);
        };
        definition.push(' ');
        definition.push_str(line);
    }
}
