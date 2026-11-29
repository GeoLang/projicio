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
    /// Transform a coordinate between two CRSs, with PROJ 9.8.1's choice of operation.
    /// Each CRS is an EPSG code, WKT, PROJJSON, or a legacy PROJ string starting with +.
    /// A CRS whose first axis points north takes and prints longitude then latitude, or
    /// easting then northing. Other CRSs keep their own axis order.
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
        no_ballpark,
        only_best,
    } = cli.command;
    let options = projicio_core::CrsToCrsOptions {
        allow_ballpark: !no_ballpark,
        only_best,
    };
    let result = projicio_core::Transform::with_options(&from, &to, options)
        .and_then(|transform| transform.convert(x, y));
    match result {
        Ok((rx, ry)) => println!("{rx} {ry}"),
        Err(error) => fail(error),
    }
}
