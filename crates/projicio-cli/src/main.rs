use clap::Parser;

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
    /// Transform a coordinate between two CRSs, with PROJ 9.9.0's choice of operation.
    /// Each CRS is an EPSG code, WKT, PROJJSON, or a legacy PROJ string starting with +.
    /// A CRS whose first axis points north takes and prints longitude then latitude, or
    /// easting then northing. Other CRSs keep their own axis order. A vertical CRS takes and
    /// prints x and y in the order of the operation that runs, so a vertical target reached
    /// from EPSG:4979 prints latitude first. Prints three values, the height last, as cs2cs
    /// does.
    Transform {
        /// Source CRS
        #[arg(long)]
        from: String,
        /// Target CRS
        #[arg(long)]
        to: String,
        /// X coordinate (or longitude)
        x: f64,
        /// Y coordinate (or latitude)
        y: f64,
        /// Z coordinate (or height), 0 when left out, as cs2cs reads a line without a third column
        #[arg(default_value_t = 0.0)]
        z: f64,
        /// Leave out every operation that is or contains a ballpark transformation, as cs2cs --no-ballpark
        #[arg(long)]
        no_ballpark: bool,
        /// Raise where the best operation for the point cannot run, as cs2cs --only-best
        #[arg(long)]
        only_best: bool,
    },
}

fn fail(error: impl std::fmt::Display) -> ! {
    eprintln!("Error: {error}");
    std::process::exit(1);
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

    let Commands::Transform {
        from,
        to,
        x,
        y,
        z,
        no_ballpark,
        only_best,
    } = cli.command;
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
    let options = projicio_core::CrsToCrsOptions {
        allow_ballpark: !no_ballpark,
        only_best,
        proj4_init_rules,
    };
    let result = projicio_core::Transform::with_options(&from, &to, options)
        .and_then(|transform| transform.convert(projicio_core::Coord3d::new(x, y, z)));
    match result {
        Ok(converted) => println!("{} {} {}", converted.x, converted.y, converted.z),
        Err(error) => fail(error),
    }
}
