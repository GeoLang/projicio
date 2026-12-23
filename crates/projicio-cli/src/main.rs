use std::io::Write;
use std::path::PathBuf;

use clap::Parser;

mod adjust;

#[derive(Parser)]
#[command(name = "projicio", about = "Coordinate transformation CLI")]
struct Cli {
    /// Register a datum shift grid file (NTv2, NTv1, CTable2 or PROJ GeoTIFF) as NAME=PATH,
    /// repeatable (e.g. --grid us_noaa_conus.tif=/data/us_noaa_conus.tif)
    #[arg(long, global = true, value_name = "NAME=PATH")]
    grid: Vec<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(clap::Subcommand)]
enum Commands {
    /// Transform a coordinate between two CRSs, with PROJ 9.9.1's choice of operation.
    /// Each CRS is an EPSG code, WKT, PROJJSON, or a legacy PROJ string starting with +.
    /// A CRS whose first axis points north takes and prints longitude then latitude, or
    /// easting then northing. Other CRSs keep their own axis order. A vertical CRS takes and
    /// prints x and y in the order of the other CRS. Prints three values, the height last,
    /// as cs2cs does. Without X and Y, reads lines of x y or x y z from stdin and prints one
    /// line per point.
    Transform(TransformArguments),
    /// Print a transform between two CRSs as the JSON text transform --saved and projicio-wasm's
    /// SavedTransform load without searching for operations. The grids given with --grid decide
    /// which operations it holds, and must be registered again where it runs
    SaveTransform(SaveTransformArguments),
    #[command(
        about = "Convert points by bilinear interpolation over a box, within a maximum error of transform at the points checked",
        long_about = "Convert points through an approximation grid: bilinear interpolation of target coordinates over a box in the source CRS, checked against transform at the cell corners, edge midpoints and centres, with a curvature estimate from the Jacobians at the corners. Reads lines of x y or x y z from stdin in the axis order of transform, prints one line per point with z unchanged, and prints the number of grid cells to stderr"
    )]
    Approximate(ApproximateArguments),
    #[command(
        about = "Transform a box between two CRSs as PROJ's proj_trans_bounds does, densifying each edge and searching between samples for each output coordinate's extreme. Coordinates are in the axis order transform takes. Prints min x, min y, max x and max y. A geographic target whose longitudes cross the antimeridian gives min x greater than max x",
        allow_negative_numbers = true
    )]
    Bounds(BoundsArguments),
    #[command(
        about = "Check that a traverse closes, from an Esri traverse file",
        long_about = "Compute the points of an Esri traverse file, its misclosure at the EP point, its perimeter and closure ratio, and the area when EP is SP. Curves are measured along the arc. AD courses are not read"
    )]
    Traverse(TraverseArguments),
    #[command(
        about = "Adjust a survey network by least squares, from a STAR*NET data file",
        long_about = "Adjust a survey network by least squares, from a STAR*NET data file. Prints sigma zero with its 95% chi-squared interval, each station with its standard errors and error ellipse, and each measurement with its residual. A residual over 3.29 of its standard deviations is marked SUSPECT. --measurements is grid when distances and angles are reduced already, and ground when they are as measured. Each measured station needs a C line with approximate coordinates"
    )]
    Adjust(adjust::AdjustArguments),
}

#[derive(clap::Args)]
struct TraverseArguments {
    #[arg(help = "Esri traverse file, with DT, DU, SP, EP, DD, TC and NC lines")]
    file: PathBuf,
    #[arg(
        long,
        help = "Length unit of the file: metre, foot, us-survey-foot, chain, rod or vara=<metres>"
    )]
    unit: projicio_survey::LengthUnit,
    #[arg(
        long,
        help = "Spread the misclosure over the courses, and print the points and area after it"
    )]
    adjust: Option<AdjustmentRule>,
    #[arg(long, value_parser = adjust::error_size, required_if_eq("adjust", "least-squares"), help = "Standard error of a course's distance, for least squares")]
    distance_error: Option<f64>,
    #[arg(long, value_parser = adjust::error_size, requires = "distance_error", default_value_t = 0.0, help = "Parts per million of the distance, added to --distance-error as the root of the sum of squares")]
    distance_ppm: f64,
    #[arg(long, value_parser = adjust::error_size, required_if_eq("adjust", "least-squares"), help = "Standard error of a course's direction in seconds, for least squares")]
    direction_error: Option<f64>,
}

impl TraverseArguments {
    fn adjustment_rule(&self) -> Result<Option<projicio_survey::AdjustmentRule>, String> {
        let rule = match (self.adjust, self.distance_error, self.direction_error) {
            (None, None, None) => return Ok(None),
            (Some(AdjustmentRule::Compass), None, None) => projicio_survey::AdjustmentRule::Compass,
            (Some(AdjustmentRule::Transit), None, None) => projicio_survey::AdjustmentRule::Transit,
            (Some(AdjustmentRule::LeastSquares), Some(constant), Some(direction_seconds)) => {
                projicio_survey::AdjustmentRule::LeastSquares(projicio_survey::CourseErrors {
                    distance: projicio_survey::DistanceError {
                        constant,
                        parts_per_million: self.distance_ppm,
                    },
                    direction_radians: direction_seconds * adjust::SECOND_RADIANS,
                })
            }
            _ => {
                return Err(
                    "--distance-error and --direction-error are for --adjust least-squares, which needs both"
                        .to_string(),
                );
            }
        };
        Ok(Some(rule))
    }
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum AdjustmentRule {
    Compass,
    Transit,
    LeastSquares,
}

#[derive(clap::Args)]
struct BoundsArguments {
    #[arg(long, help = "Source CRS")]
    from: String,
    #[arg(long, help = "Target CRS")]
    to: String,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    #[arg(long, default_value_t = projicio_core::RECOMMENDED_DENSIFY_POINTS, help = "Points added between the corners of each edge")]
    densify: usize,
}

#[derive(clap::Args)]
struct ApproximateArguments {
    #[arg(long, help = "Source CRS")]
    from: String,
    #[arg(long, help = "Target CRS")]
    to: String,
    #[arg(
        long,
        allow_negative_numbers = true,
        help = "Smallest x of the box, in the source CRS"
    )]
    min_x: f64,
    #[arg(
        long,
        allow_negative_numbers = true,
        help = "Smallest y of the box, in the source CRS"
    )]
    min_y: f64,
    #[arg(
        long,
        allow_negative_numbers = true,
        help = "Largest x of the box, in the source CRS"
    )]
    max_x: f64,
    #[arg(
        long,
        allow_negative_numbers = true,
        help = "Largest y of the box, in the source CRS"
    )]
    max_y: f64,
    #[arg(
        long,
        help = "Largest distance in target CRS units between an interpolated point and transform at each checked point"
    )]
    maximum_error: f64,
}

#[derive(clap::Args)]
struct SaveTransformArguments {
    /// Source CRS
    #[arg(long)]
    from: String,
    /// Target CRS
    #[arg(long)]
    to: String,
    /// Leave out every operation that is or contains a ballpark transformation, as cs2cs --no-ballpark
    #[arg(long)]
    no_ballpark: bool,
    /// Raise where the best operation for the point cannot run, as cs2cs --only-best
    #[arg(long)]
    only_best: bool,
}

#[derive(clap::Args)]
struct TransformArguments {
    /// Source CRS
    #[arg(long, required_unless_present = "saved", conflicts_with = "saved")]
    from: Option<String>,
    /// Target CRS
    #[arg(long, required_unless_present = "saved", conflicts_with = "saved")]
    to: Option<String>,
    /// Run the transform a save-transform file holds, in place of --from and --to
    #[arg(long, value_name = "FILE")]
    saved: Option<PathBuf>,
    /// X coordinate (or longitude)
    #[arg(requires = "y")]
    x: Option<f64>,
    /// Y coordinate (or latitude)
    y: Option<f64>,
    /// Z coordinate (or height), 0 when left out, as cs2cs reads a line without a third column
    #[arg(default_value_t = 0.0)]
    z: f64,
    /// Leave out every operation that is or contains a ballpark transformation, as cs2cs --no-ballpark
    #[arg(long, conflicts_with = "saved")]
    no_ballpark: bool,
    /// Raise where the best operation for the point cannot run, as cs2cs --only-best
    #[arg(long, conflicts_with = "saved")]
    only_best: bool,
    /// After each converted point, print the derivatives of the output x, y and z by the
    /// input x, y and z, one output coordinate per line, from central differences through
    /// the operation chosen for the point
    #[arg(long)]
    jacobian: bool,
    /// Print to stderr the operation that ran and the more accurate operations skipped
    /// because a grid they need is not registered
    #[arg(long)]
    explain: bool,
}

fn fail(error: impl std::fmt::Display) -> ! {
    eprintln!("Error: {error}");
    std::process::exit(1);
}

fn jacobian_lines(jacobian: &projicio_core::Jacobian) -> String {
    format!(
        "{} {} {}\n{} {} {}\n{} {} {}",
        jacobian.x_per_x,
        jacobian.x_per_y,
        jacobian.x_per_z,
        jacobian.y_per_x,
        jacobian.y_per_y,
        jacobian.y_per_z,
        jacobian.z_per_x,
        jacobian.z_per_y,
        jacobian.z_per_z
    )
}

fn labelled(name: &str, code: Option<&str>, step_codes: &[String]) -> String {
    let named = match code {
        Some(code) => format!("{code} {name}"),
        None => name.to_string(),
    };
    let steps_repeat_code = matches!(step_codes, [only] if Some(only.as_str()) == code);
    if step_codes.is_empty() || steps_repeat_code {
        return named;
    }
    format!("{named} [steps {}]", step_codes.join(", "))
}

fn explanation_lines(choice: &projicio_core::operation_factory::OperationChoice) -> String {
    let chosen = &choice.chosen;
    let accuracy = match chosen.accuracy {
        Some(metres) => format!("accuracy {metres} m"),
        None => "accuracy unknown".to_string(),
    };
    let ballpark = if chosen.is_ballpark { ", ballpark" } else { "" };
    let mut lines = format!(
        "ran {}, {accuracy}{ballpark}\n",
        labelled(&chosen.name, chosen.code.as_deref(), &chosen.step_codes)
    );
    for skipped in &choice.skipped {
        let grids: Vec<String> = skipped
            .missing_grids
            .iter()
            .map(|grid| match &grid.url {
                Some(url) => format!("{} ({url})", grid.name),
                None => grid.name.clone(),
            })
            .collect();
        lines.push_str(&format!(
            "skipped {}, accuracy {} m, needs {}\n",
            labelled(&skipped.name, skipped.code.as_deref(), &skipped.step_codes),
            skipped.accuracy,
            grids.join(", ")
        ));
    }
    lines
}

struct PointColumns {
    x: Vec<f64>,
    y: Vec<f64>,
    z: Vec<f64>,
}

fn read_point_columns() -> PointColumns {
    let mut columns = PointColumns {
        x: Vec::new(),
        y: Vec::new(),
        z: Vec::new(),
    };
    for (line_index, line) in std::io::stdin().lines().enumerate() {
        let line = line.unwrap_or_else(|error| fail(error));
        let line_number = line_index + 1;
        let values: Vec<f64> = line
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .unwrap_or_else(|error| fail(format!("line {line_number} {line:?}: {error}")));
        let [x, y, z] = match values[..] {
            [x, y] => [x, y, 0.0],
            [x, y, z] => [x, y, z],
            _ => fail(format!(
                "line {line_number} {line:?} has {} values, wants x y or x y z",
                values.len()
            )),
        };
        columns.x.push(x);
        columns.y.push(y);
        columns.z.push(z);
    }
    columns
}

fn approximate(arguments: ApproximateArguments, options: projicio_core::CrsToCrsOptions) {
    let transform = projicio_core::Transform::with_options(&arguments.from, &arguments.to, options)
        .unwrap_or_else(|error| fail(error));
    let bounds = projicio_core::Bounds {
        min_x: arguments.min_x,
        min_y: arguments.min_y,
        max_x: arguments.max_x,
        max_y: arguments.max_y,
    };
    let grid = transform
        .approximation_grid(bounds, arguments.maximum_error)
        .unwrap_or_else(|error| fail(error));
    eprintln!("{} cells", grid.cell_count());
    let PointColumns {
        x: mut x_column,
        y: mut y_column,
        z: z_column,
    } = read_point_columns();
    if let Err(error) = grid.convert_columns(&mut x_column, &mut y_column) {
        fail(error);
    }
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    for ((x, y), z) in x_column.iter().zip(&y_column).zip(&z_column) {
        writeln!(output, "{x} {y} {z}").unwrap_or_else(|error| fail(error));
    }
    output.flush().unwrap_or_else(|error| fail(error));
}

fn transform_bounds(arguments: BoundsArguments, options: projicio_core::CrsToCrsOptions) {
    let bounds = projicio_core::Bounds {
        min_x: arguments.min_x,
        min_y: arguments.min_y,
        max_x: arguments.max_x,
        max_y: arguments.max_y,
    };
    let result = projicio_core::Transform::with_options(&arguments.from, &arguments.to, options)
        .and_then(|transform| transform.transform_bounds(bounds, arguments.densify));
    match result {
        Ok(bounds) => println!(
            "{} {} {} {}",
            bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y
        ),
        Err(error) => fail(error),
    }
}

fn traverse_report(
    text: &str,
    unit: projicio_survey::LengthUnit,
    adjust: Option<projicio_survey::AdjustmentRule>,
) -> Result<String, projicio_survey::Error> {
    let file = projicio_survey::EsriTraverseFile::parse(text)?;
    let end = file
        .end
        .ok_or(projicio_survey::Error::MissingTraverseFileLine { code: "EP" })?;
    let entered = projicio_survey::Traverse::new(file.start, file.courses, end)?;
    let adjusted = adjust.map(|rule| entered.adjusted(rule)).transpose()?;
    let shown = adjusted.as_ref().unwrap_or(&entered);

    let mut lines: Vec<String> = shown
        .points()
        .iter()
        .enumerate()
        .map(|(index, point)| {
            format!(
                "point {} {:.4} {:.4}",
                index + 1,
                point.easting,
                point.northing
            )
        })
        .collect();
    let misclosure = entered.misclosure();
    let direction = misclosure
        .direction()
        .map_or("none".to_string(), |direction| direction.quadrant_bearing());
    lines.push(format!(
        "misclosure {:.4} {:.4}, length {:.4}, direction {direction}",
        misclosure.easting,
        misclosure.northing,
        misclosure.length()
    ));
    lines.push(match entered.closure_ratio() {
        Some(ratio) => format!("closure ratio 1:{ratio:.0}"),
        None => "closure ratio none, the misclosure is zero".to_string(),
    });
    lines.push(format!("perimeter {:.4}", entered.perimeter()));
    lines.push(match shown.area() {
        Ok(area) => format!(
            "area {area:.2} square units, {:.4} acres, {:.2} square metres",
            unit.acres(area),
            area * unit.metres().powi(2)
        ),
        Err(projicio_survey::NoArea::EndIsNotStart) => "area none, EP is not SP".to_string(),
        Err(reason) => format!("area none, {reason}"),
    });
    Ok(lines.join("\n"))
}

fn main() {
    let cli = Cli::parse();

    for spec in &cli.grid {
        let Some((name, path)) = spec.split_once('=') else {
            fail(format!("--grid wants NAME=PATH, got {spec:?}"));
        };
        if let Err(error) = projicio_core::horizontal_shift_grid::register_file(name, path) {
            fail(error);
        }
    }

    // cs2cs turns the PROJ.4 init rules on when PROJ_USE_PROJ4_INIT_RULES is unset
    let proj4_init_rules = match std::env::var("PROJ_USE_PROJ4_INIT_RULES")
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
    {
        Err(std::env::VarError::NotPresent) => true,
        Ok("yes" | "on" | "true") => true,
        Ok("no" | "off" | "false") => false,
        _ => fail("Invalid value for PROJ_USE_PROJ4_INIT_RULES"),
    };
    let TransformArguments {
        from,
        to,
        saved,
        x,
        y,
        z,
        no_ballpark,
        only_best,
        jacobian,
        explain,
    } = match cli.command {
        Commands::Transform(arguments) => arguments,
        Commands::Approximate(arguments) => {
            let options = projicio_core::CrsToCrsOptions {
                proj4_init_rules,
                ..projicio_core::CrsToCrsOptions::default()
            };
            return approximate(arguments, options);
        }
        Commands::Bounds(arguments) => {
            let options = projicio_core::CrsToCrsOptions {
                proj4_init_rules,
                ..projicio_core::CrsToCrsOptions::default()
            };
            return transform_bounds(arguments, options);
        }
        Commands::Traverse(arguments) => {
            let text = std::fs::read_to_string(&arguments.file)
                .unwrap_or_else(|error| fail(format!("{}: {error}", arguments.file.display())));
            let rule = arguments
                .adjustment_rule()
                .unwrap_or_else(|error| fail(error));
            match traverse_report(&text, arguments.unit, rule) {
                Ok(report) => println!("{report}"),
                Err(error) => fail(error),
            }
            return;
        }
        Commands::Adjust(arguments) => {
            let text = std::fs::read_to_string(&arguments.file)
                .unwrap_or_else(|error| fail(format!("{}: {error}", arguments.file.display())));
            match arguments.adjusted(&text) {
                Ok(adjustment) if arguments.json => println!("{}", adjustment.to_json()),
                Ok(adjustment) => println!("{}", adjust::text_report(&adjustment)),
                Err(error) => fail(error),
            }
            return;
        }
        Commands::SaveTransform(arguments) => {
            let options = projicio_core::CrsToCrsOptions {
                allow_ballpark: !arguments.no_ballpark,
                only_best: arguments.only_best,
                proj4_init_rules,
                ..projicio_core::CrsToCrsOptions::default()
            };
            let transform =
                projicio_core::Transform::with_options(&arguments.from, &arguments.to, options)
                    .unwrap_or_else(|error| fail(error));
            println!("{}", transform.to_saved());
            return;
        }
    };
    let transform = match (saved, from, to) {
        (Some(path), _, _) => {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| fail(format!("{}: {error}", path.display())));
            projicio_core::Transform::from_saved(&text).unwrap_or_else(|error| fail(error))
        }
        (None, Some(from), Some(to)) => {
            let options = projicio_core::CrsToCrsOptions {
                allow_ballpark: !no_ballpark,
                only_best,
                proj4_init_rules,
                ..projicio_core::CrsToCrsOptions::default()
            };
            projicio_core::Transform::with_options(&from, &to, options)
                .unwrap_or_else(|error| fail(error))
        }
        _ => fail("transform wants --from and --to, or --saved"),
    };
    if let (Some(x), Some(y)) = (x, y) {
        let point = projicio_core::Coord3d::new(x, y, z);
        match transform.convert(point) {
            Ok(converted) => println!("{} {} {}", converted.x, converted.y, converted.z),
            Err(error) => fail(error),
        }
        if jacobian {
            match transform.jacobian(point) {
                Ok(jacobian) => println!("{}", jacobian_lines(&jacobian)),
                Err(error) => fail(error),
            }
        }
        if explain {
            match transform.explain(point) {
                Ok(choice) => eprint!("{}", explanation_lines(&choice)),
                Err(error) => fail(error),
            }
        }
        return;
    }

    let PointColumns {
        x: mut x_column,
        y: mut y_column,
        z: mut z_column,
    } = read_point_columns();
    let jacobians: Option<Vec<projicio_core::Jacobian>> = jacobian.then(|| {
        (0..x_column.len())
            .map(|index| {
                transform.jacobian(projicio_core::Coord3d::new(
                    x_column[index],
                    y_column[index],
                    z_column[index],
                ))
            })
            .collect::<Result<_, _>>()
            .unwrap_or_else(|error| fail(error))
    });
    if explain {
        for index in 0..x_column.len() {
            let point =
                projicio_core::Coord3d::new(x_column[index], y_column[index], z_column[index]);
            match transform.explain(point) {
                Ok(choice) => eprint!("line {}\n{}", index + 1, explanation_lines(&choice)),
                Err(error) => fail(error),
            }
        }
    }
    if let Err(error) = transform.convert_columns(&mut x_column, &mut y_column, Some(&mut z_column))
    {
        fail(error);
    }
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    for (index, ((x, y), z)) in x_column.iter().zip(&y_column).zip(&z_column).enumerate() {
        writeln!(output, "{x} {y} {z}").unwrap_or_else(|error| fail(error));
        if let Some(jacobians) = &jacobians {
            writeln!(output, "{}", jacobian_lines(&jacobians[index]))
                .unwrap_or_else(|error| fail(error));
        }
    }
    output.flush().unwrap_or_else(|error| fail(error));
}

#[cfg(test)]
mod tests {
    use super::*;

    // BLM, Specifications for Descriptions of Land, chapter III
    const DEED_WITH_A_CURVE: &str = "DT QB
DU DMS
SP 1000 2000
EP 1000 2000
DD S0-16-0W 450.78
DD S89-54-41W 1325.26
DD N0-12-0E 823.02
DD S78-48-0E 462.00
TC R 419.43 D 42-57-0 R
DD S35-51-0E 327.16
DD N70-20-2E 447.26
";

    #[test]
    fn a_traverse_report_has_the_points_misclosure_ratio_and_area() {
        let foot = projicio_survey::LengthUnit::UsSurveyFoot;
        let report = traverse_report(DEED_WITH_A_CURVE, foot, None).unwrap();
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(lines.len(), 12, "{report}");
        assert_eq!(lines[1], "point 2 997.9020 1549.2249");
        assert_eq!(lines[7], "point 8 999.9977 1999.9972");
        assert_eq!(
            lines[8],
            "misclosure -0.0023 -0.0028, length 0.0036, direction S 38°43'57\" W"
        );
        assert_eq!(lines[10], "perimeter 4149.8927");
        assert!(lines[11].contains(" 17.6419 acres"), "{report}");

        let adjusted = traverse_report(
            DEED_WITH_A_CURVE,
            foot,
            Some(projicio_survey::AdjustmentRule::Compass),
        )
        .unwrap();
        let lines: Vec<&str> = adjusted.lines().collect();
        assert_eq!(lines[7], "point 8 1000.0000 2000.0000");
        assert!(lines[8].contains("length 0.0036"), "{adjusted}");
    }

    #[test]
    fn a_traverse_report_has_the_reason_there_is_no_area() {
        let area_line = |text: &str| {
            let report =
                traverse_report(text, projicio_survey::LengthUnit::UsSurveyFoot, None).unwrap();
            report.lines().last().unwrap().to_string()
        };
        let mistyped = DEED_WITH_A_CURVE.replace("S35-51-0E 327.16", "S35-51-0W 827.16");
        assert_eq!(
            area_line(&mistyped),
            "area none, course 2 and course 6 cross or overlap"
        );
        let elsewhere = DEED_WITH_A_CURVE.replace("EP 1000 2000", "EP 1000 2001");
        assert_eq!(area_line(&elsewhere), "area none, EP is not SP");
    }

    #[test]
    fn a_traverse_file_with_no_end_point_raises() {
        let open = DEED_WITH_A_CURVE.replace("EP 1000 2000\n", "");
        let report = traverse_report(&open, projicio_survey::LengthUnit::Metre, None);
        assert_eq!(
            report,
            Err(projicio_survey::Error::MissingTraverseFileLine { code: "EP" })
        );
    }

    #[derive(Parser)]
    struct TestCli {
        #[command(flatten)]
        arguments: TraverseArguments,
    }

    fn adjustment_rule(options: &str) -> Result<Option<projicio_survey::AdjustmentRule>, String> {
        let words = ["traverse", "deed.txt", "--unit", "us-survey-foot"]
            .into_iter()
            .chain(options.split_whitespace());
        TestCli::try_parse_from(words)
            .map_err(|error| error.to_string())?
            .arguments
            .adjustment_rule()
    }

    #[test]
    fn a_least_squares_traverse_needs_its_standard_errors() {
        let rule =
            adjustment_rule("--adjust least-squares --distance-error 0.02 --direction-error 10")
                .unwrap();
        let foot = projicio_survey::LengthUnit::UsSurveyFoot;
        let report = traverse_report(DEED_WITH_A_CURVE, foot, rule).unwrap();
        assert!(report.contains("point 8 1000.0000 2000.0000"), "{report}");
        let missing = adjustment_rule("--adjust least-squares --distance-error 0.02").unwrap_err();
        assert!(missing.contains("--direction-error"), "{missing}");
        let unused = adjustment_rule("--adjust compass --distance-error 0.02").unwrap_err();
        assert!(unused.contains("least-squares"), "{unused}");
    }
}
