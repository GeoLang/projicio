# proof: projicio reads a CF grid_mapping variable without crs_wkt as GDAL 3.12.4's netCDF driver reads it, and writes the grid_mapping attributes GDAL writes
# input: every current EPSG geographic 2D CRS and every current EPSG projected CRS whose method CF has a grid mapping for, each written by
#        gdal_translate -of netCDF -a_srs EPSG:<code>, then copied through ncdump and ncgen without its crs_wkt and spatial_ref attributes,
#        plus hand-written CDL files for the grid mappings and attribute forms no EPSG CRS gives (geostationary, rotated pole, earth_radius, km, text parallels)
# read: GDAL opens the copy with PRESERVE_AXIS_UNIT_IN_CRS=YES, which keeps the CRS importFromCF1 builds, and its WKT2 2019 is compared with
#       Crs::from_cf_grid_mapping of the same attributes and x/y units through projicio's is_equivalent_to(Equivalent)
# write: Crs::to_cf_grid_mapping of projicio's registry CRS of the EPSG code is compared with the attributes and x units GDAL wrote, crs_wkt by
#        is_equivalent_to and numbers to 1e-12 relative
# pass: no failure; a refusal is allowed only where GDAL reads a rotated pole projicio has no DerivedGeographicCRS for, where GDAL falls back
#       on the geographic base CRS of a grid mapping it does not read, or where GDAL writes a grid mapping its own reader does not read or no x units
import json
import multiprocessing
import os
import sqlite3
import subprocess
import sys
import tempfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor

binary = sys.argv[1]
proj_db = sys.argv[2] if len(sys.argv) > 2 else "/usr/share/proj/proj.db"

# the EPSG methods of CF's grid mappings, and those GDAL writes under a CF grid_mapping_name
CF_METHODS = {
    9822: "albers_conical_equal_area",
    1125: "azimuthal_equidistant",
    9832: "azimuthal_equidistant (Modified Azimuthal Equidistant)",
    9820: "lambert_azimuthal_equal_area",
    1027: "lambert_azimuthal_equal_area (spherical)",
    9801: "lambert_conformal_conic (1SP)",
    9802: "lambert_conformal_conic (2SP)",
    9835: "lambert_cylindrical_equal_area",
    9834: "lambert_cylindrical_equal_area (spherical)",
    9804: "mercator (variant A)",
    9805: "mercator (variant B)",
    1026: "mercator (spherical)",
    1024: "mercator (Popular Visualisation Pseudo Mercator)",
    9812: "oblique_mercator (Hotine variant A)",
    9815: "oblique_mercator (Hotine variant B)",
    9840: "orthographic",
    9810: "polar_stereographic (variant A)",
    9829: "polar_stereographic (variant B)",
    9809: "stereographic (Oblique Stereographic)",
    9807: "transverse_mercator",
    9838: "vertical_perspective",
}
# the grid_mapping_name values OGRSpatialReference::importFromCF1 reads
GDAL_READS = {
    "albers_conical_equal_area",
    "azimuthal_equidistant",
    "cylindrical_equal_area",
    "lambert_azimuthal_equal_area",
    "lambert_cylindrical_equal_area",
    "lambert_conformal_conic",
    "transverse_mercator",
    "latitude_longitude",
    "mercator",
    "orthographic",
    "polar_stereographic",
    "stereographic",
    "geostationary",
    "rotated_latitude_longitude",
}

PROJECTED_COORDINATES = """\tdouble x(x) ;
\t\tx:standard_name = "projection_x_coordinate" ;
{x_units}\tdouble y(y) ;
\t\ty:standard_name = "projection_y_coordinate" ;
{y_units}"""
GEOGRAPHIC_COORDINATES = """\tdouble x(x) ;
\t\tx:standard_name = "longitude" ;
\t\tx:units = "degrees_east" ;
\tdouble y(y) ;
\t\ty:standard_name = "latitude" ;
\t\ty:units = "degrees_north" ;
"""
ROTATED_COORDINATES = """\tdouble x(x) ;
\t\tx:standard_name = "grid_longitude" ;
\t\tx:units = "degrees" ;
\tdouble y(y) ;
\t\ty:standard_name = "grid_latitude" ;
\t\ty:units = "degrees" ;
"""
GOES_16 = {
    "grid_mapping_name": "geostationary",
    "perspective_point_height": 35786023.0,
    "semi_major_axis": 6378137.0,
    "semi_minor_axis": 6356752.31414,
    "longitude_of_projection_origin": -75.0,
    "sweep_angle_axis": "x",
}
# hand-written grid mappings: name, coordinates, x/y units or None, attributes
SYNTHETIC = [
    ("GOES-16 geostationary, sweep x", "projected", "m", GOES_16),
    ("geostationary, sweep y, no ellipsoid", "projected", "m", {**GOES_16, "sweep_angle_axis": "y", "semi_major_axis": None, "semi_minor_axis": None}),
    ("Meteosat geostationary, sweep y", "projected", "m", {"grid_mapping_name": "geostationary", "perspective_point_height": 35785831.0, "semi_major_axis": 6378169.0, "semi_minor_axis": 6356583.8, "longitude_of_projection_origin": 0.0, "sweep_angle_axis": "y"}),
    ("rotated pole", "rotated", None, {"grid_mapping_name": "rotated_latitude_longitude", "grid_north_pole_latitude": 39.25, "grid_north_pole_longitude": -162.0}),
    ("rotated pole without grid_mapping_name", "rotated", None, {"grid_north_pole_latitude": 39.25, "grid_north_pole_longitude": -162.0}),
    ("stereographic on earth_radius", "projected", "m", {"grid_mapping_name": "stereographic", "latitude_of_projection_origin": 60.0, "longitude_of_projection_origin": 10.0, "scale_factor_at_projection_origin": 0.9999, "false_easting": 1000.0, "false_northing": 2000.0, "earth_radius": 6371229.0}),
    ("WRF lambert_conformal_conic of one parallel", "projected", "m", {"grid_mapping_name": "lambert_conformal_conic", "standard_parallel": 25.0, "latitude_of_projection_origin": 25.0, "longitude_of_central_meridian": -95.0, "earth_radius": 6371229.0}),
    ("lambert_conformal_conic with one parallel and a scale factor", "projected", "m", {"grid_mapping_name": "lambert_conformal_conic", "standard_parallel": 40.0, "latitude_of_projection_origin": 40.0, "longitude_of_central_meridian": 5.0, "scale_factor_at_projection_origin": 0.9998, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257222101}),
    ("lambert_conformal_conic with text parallels", "projected", "m", {"grid_mapping_name": "lambert_conformal_conic", "standard_parallel": "30.0 60.0", "latitude_of_projection_origin": 45.0, "longitude_of_central_meridian": 10.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("Daymet lambert_conformal_conic", "projected", "m", {"grid_mapping_name": "lambert_conformal_conic", "longitude_of_central_meridian": -100.0, "latitude_of_projection_origin": 42.5, "false_easting": 0.0, "false_northing": 0.0, "standard_parallel": [25.0, 60.0], "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("transverse_mercator in km", "projected", "km", {"grid_mapping_name": "transverse_mercator", "longitude_of_central_meridian": 9.0, "scale_factor_at_central_meridian": 0.9996, "false_easting": 500.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257222101}),
    ("transverse_mercator with semi_minor_axis", "projected", "m", {"grid_mapping_name": "transverse_mercator", "longitude_of_central_meridian": -3.0, "latitude_of_projection_origin": 49.0, "scale_factor_at_central_meridian": 0.9996012717, "false_easting": 400000.0, "false_northing": -100000.0, "semi_major_axis": 6377563.396, "semi_minor_axis": 6356256.909}),
    ("transverse_mercator with no ellipsoid", "projected", "m", {"grid_mapping_name": "transverse_mercator", "longitude_of_central_meridian": 15.0, "scale_factor_at_central_meridian": 0.9996, "false_easting": 500000.0}),
    ("mercator with names", "projected", "m", {"grid_mapping_name": "mercator", "standard_parallel": 20.0, "longitude_of_projection_origin": 100.0, "horizontal_datum_name": "WGS_1984", "reference_ellipsoid_name": "WGS 84", "prime_meridian_name": "Greenwich", "geographic_crs_name": "WGS 84", "projected_crs_name": "World Mercator at 20N", "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("mercator with a latitude of origin", "projected", "m", {"grid_mapping_name": "mercator", "latitude_of_projection_origin": 10.0, "longitude_of_projection_origin": 0.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("albers_conical_equal_area of one parallel", "projected", "m", {"grid_mapping_name": "albers_conical_equal_area", "standard_parallel": 45.0, "longitude_of_central_meridian": -96.0, "latitude_of_projection_origin": 23.0, "spherical_earth_radius_meters": 6370997.0}),
    ("polar_stereographic at the pole", "projected", "m", {"grid_mapping_name": "polar_stereographic", "standard_parallel": 90.0, "straight_vertical_longitude_from_pole": -45.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("polar_stereographic at the pole without units", "projected", None, {"grid_mapping_name": "polar_stereographic", "standard_parallel": 90.0, "straight_vertical_longitude_from_pole": -45.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("south polar_stereographic of a scale factor", "projected", "m", {"grid_mapping_name": "polar_stereographic", "latitude_of_projection_origin": -90.0, "scale_factor_at_projection_origin": 0.994, "straight_vertical_longitude_from_pole": 0.0, "false_easting": 2000000.0, "false_northing": 2000000.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("north polar lambert_azimuthal_equal_area", "projected", "m", {"grid_mapping_name": "lambert_azimuthal_equal_area", "latitude_of_projection_origin": 90.0, "longitude_of_projection_origin": 0.0, "semi_major_axis": 6378137.0, "inverse_flattening": 298.257223563}),
    ("EASE-Grid lambert_cylindrical_equal_area on a sphere", "projected", "m", {"grid_mapping_name": "lambert_cylindrical_equal_area", "standard_parallel": 30.0, "longitude_of_central_meridian": 0.0, "earth_radius": 6371228.0}),
    ("orthographic on a sphere", "projected", "m", {"grid_mapping_name": "orthographic", "latitude_of_projection_origin": 40.0, "longitude_of_projection_origin": -100.0, "semi_major_axis": 6371000.0}),
    ("azimuthal_equidistant", "projected", "m", {"grid_mapping_name": "azimuthal_equidistant", "latitude_of_projection_origin": 51.0, "longitude_of_projection_origin": 0.5, "semi_major_axis": 6378137.0, "semi_minor_axis": 6356752.314245}),
    ("latitude_longitude without ellipsoid", "geographic", None, {"grid_mapping_name": "latitude_longitude"}),
    ("latitude_longitude on a sphere with a prime meridian", "geographic", None, {"grid_mapping_name": "latitude_longitude", "earth_radius": 6371000.0, "longitude_of_prime_meridian": 2.33722917}),
    ("sinusoidal", "projected", "m", {"grid_mapping_name": "sinusoidal", "longitude_of_projection_origin": 0.0, "semi_major_axis": 6371007.181}),
]


def cdl_value(value):
    if isinstance(value, str):
        return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'
    values = value if isinstance(value, list) else [value]
    return ", ".join(repr(float(number)) for number in values)


def synthetic_cdl(coordinates, units, attributes):
    if coordinates == "projected":
        unit_line = "\t\t{axis}:units = " + (cdl_value(units) + " ;\n" if units else "")
        coordinate_lines = PROJECTED_COORDINATES.format(
            x_units=unit_line.format(axis="x") if units else "", y_units=unit_line.format(axis="y") if units else ""
        )
    else:
        coordinate_lines = GEOGRAPHIC_COORDINATES if coordinates == "geographic" else ROTATED_COORDINATES
    attribute_lines = "".join(
        f"\t\tcrs:{name} = {cdl_value(value)} ;\n" for name, value in attributes.items() if value is not None
    )
    return (
        "netcdf synthetic {\ndimensions:\n\tx = 4 ;\n\ty = 4 ;\nvariables:\n"
        + coordinate_lines
        + "\tchar crs ;\n"
        + attribute_lines
        + "\tfloat field(y, x) ;\n\t\tfield:grid_mapping = \"crs\" ;\n"
        + "data:\n x = 0, 1, 2, 3 ;\n y = 3, 2, 1, 0 ;\n}\n"
    )


def json_value(value):
    if isinstance(value, (list, tuple)):
        return [float(number) for number in value]
    if isinstance(value, str):
        return value
    return float(value)


def grid_mapping(path):
    # attributes of the variable the first data variable's grid_mapping names, and the x units when x and y agree
    from osgeo import gdal

    gdal.UseExceptions()
    dataset = gdal.OpenEx(path, gdal.OF_MULTIDIM_RASTER)
    root = dataset.GetRootGroup()
    data_name = next(name for name in root.GetMDArrayNames() if name not in ("x", "y", "lat", "lon"))
    data = root.OpenMDArray(data_name)
    variable = data.GetAttribute("grid_mapping").Read()
    attributes = {attribute.GetName(): json_value(attribute.Read()) for attribute in root.OpenMDArray(variable).GetAttributes()}
    units = [dimension.GetIndexingVariable().GetUnit() or None for dimension in data.GetDimensions()]
    return variable, attributes, units[0] if units[0] == units[1] else None


def without_crs_wkt(path, directory):
    cdl = subprocess.run(["ncdump", path], capture_output=True, text=True, check=True).stdout
    kept = [line for line in cdl.splitlines() if ":crs_wkt = " not in line and ":spatial_ref = " not in line]
    stripped = os.path.join(directory, "without_crs_wkt.nc")
    cdl_path = os.path.join(directory, "without_crs_wkt.cdl")
    with open(cdl_path, "w") as file:
        file.write("\n".join(kept) + "\n")
    subprocess.run(["ncgen", "-o", stripped, cdl_path], check=True)
    return stripped


def gdal_read(path):
    from osgeo import gdal

    gdal.UseExceptions()
    dataset = gdal.OpenEx(path, gdal.OF_RASTER, open_options=["PRESERVE_AXIS_UNIT_IN_CRS=YES"])
    reference = dataset.GetSpatialRef()
    return reference.ExportToWkt(["FORMAT=WKT2_2019"]) if reference else None


def read_record(path):
    _, attributes, units = grid_mapping(path)
    if units in ("degrees_east", "degrees_north"):
        units = "degrees"
    return {"attributes": attributes, "units": units, "gdal_read": gdal_read(path)}


def epsg_record(entry):
    code, kind, method = entry
    record = {"label": f"EPSG:{code}", "kind": kind, "method": method, "source_epsg": int(code)}
    with tempfile.TemporaryDirectory() as directory:
        written = os.path.join(directory, "written.nc")
        result = subprocess.run(
            ["gdal_translate", "-q", "-of", "netCDF", "-a_srs", f"EPSG:{code}", source_tif, written],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0 or not os.path.exists(written):
            record["gdal_writes"] = False
            return record
        record["gdal_writes"] = True
        variable, attributes, units = grid_mapping(written)
        record["written_variable"] = variable
        record["written"] = (
            {name: value for name, value in attributes.items() if name not in ("spatial_ref", "GeoTransform")}
            if "grid_mapping_name" in attributes
            else None
        )
        record["written_units"] = units
        record.update(read_record(without_crs_wkt(written, directory)))
    return record


def synthetic_record(case):
    label, coordinates, units, attributes = case
    with tempfile.TemporaryDirectory() as directory:
        cdl_path = os.path.join(directory, "synthetic.cdl")
        with open(cdl_path, "w") as file:
            file.write(synthetic_cdl(coordinates, units, attributes))
        path = os.path.join(directory, "synthetic.nc")
        subprocess.run(["ncgen", "-o", path, cdl_path], check=True)
        return {"label": label, "kind": "hand-written", "method": attributes.get("grid_mapping_name") or "no grid_mapping_name", "gdal_writes": True, **read_record(path)}


db = sqlite3.connect(f"file:{proj_db}?mode=ro", uri=True)
entries = [
    (code, "geographic 2D", "latitude_longitude")
    for (code,) in db.execute(
        "SELECT code FROM geodetic_crs WHERE auth_name = 'EPSG' AND deprecated = 0 AND type = 'geographic 2D'"
    )
]
entries += [
    (code, "projected", CF_METHODS[int(method_code)])
    for code, method_code in db.execute(
        "SELECT p.code, c.method_code FROM projected_crs p JOIN conversion c "
        "ON c.auth_name = p.conversion_auth_name AND c.code = p.conversion_code "
        "WHERE p.auth_name = 'EPSG' AND p.deprecated = 0 AND c.method_auth_name = 'EPSG'"
    )
    if int(method_code) in CF_METHODS
]

source_directory = tempfile.mkdtemp()
source_tif = os.path.join(source_directory, "source.tif")
from osgeo import gdal

gdal.UseExceptions()
source = gdal.GetDriverByName("GTiff").Create(source_tif, 4, 4, 1, gdal.GDT_Byte)
source.SetGeoTransform([10.0, 0.1, 0.0, 50.0, 0.0, -0.1])
source = None

# the script arrives on stdin, so workers fork rather than import it
with ProcessPoolExecutor(max_workers=16, mp_context=multiprocessing.get_context("fork")) as pool:
    records = list(pool.map(epsg_record, entries, chunksize=16))
    records += list(pool.map(synthetic_record, SYNTHETIC))

result = subprocess.run(
    [binary], input="".join(json.dumps(record) + "\n" for record in records), capture_output=True, text=True
)
if result.returncode != 0:
    sys.exit(f"PROOF FAIL: {binary} exited {result.returncode}: {result.stderr[-2000:]}")
answers = result.stdout.splitlines()
if len(answers) != len(records):
    sys.exit(f"PROOF FAIL: {len(records)} inputs, {len(answers)} answers")


def gdal_falls_back_on_the_base(record):
    name = str(record["attributes"].get("grid_mapping_name", "")).lower()
    return name not in GDAL_READS and (record["gdal_read"] or "").startswith("GEOGCRS")


def import_verdict(record, outcome):
    if outcome == "-":
        return None
    if outcome in ("equivalent", "both refuse"):
        return "pass"
    if not outcome.startswith("refused "):
        return "fail"
    rotated = "grid_north_pole_longitude" in record["attributes"]
    if rotated and "DerivedGeographicCRS" in outcome:
        return "refused, rotated pole"
    if gdal_falls_back_on_the_base(record):
        return "refused, GDAL gives the base CRS of a grid mapping it does not read"
    return "fail"


def export_verdict(record, outcome):
    if outcome == "-":
        return None
    if outcome in ("equal", "both refuse"):
        return "pass"
    if not outcome.startswith("refused "):
        return "fail"
    written = record.get("written") or {}
    if str(written.get("grid_mapping_name", "")).lower() not in GDAL_READS:
        return "refused, GDAL writes a grid mapping its reader does not read"
    if record["kind"] == "projected" and record.get("written_units") is None:
        return "refused, GDAL writes no x/y units"
    return "fail"


tally = Counter()
failures = []
for record, answer in zip(records, answers):
    import_outcome, export_outcome = answer.split("\t")
    if not record["gdal_writes"]:
        tally[("read", record["kind"], record["method"], "GDAL cannot write the file")] += 1
    for direction, outcome, verdict in (
        ("read", import_outcome, import_verdict(record, import_outcome) if record.get("attributes") is not None else None),
        ("write", export_outcome, export_verdict(record, export_outcome)),
    ):
        if verdict is None:
            continue
        tally[(direction, record["kind"], record["method"], verdict)] += 1
        if verdict == "fail":
            failures.append(f"{direction}\t{record['label']}\t{record['method']}\t{outcome}")

for (direction, kind, method, verdict), count in sorted(tally.items()):
    print(f"{direction}\t{kind}\t{method}\t{verdict}\t{count}")
for failure in failures:
    print(failure)

totals = Counter()
for (direction, _, _, verdict), count in tally.items():
    totals[(direction, "pass" if verdict == "pass" else "fail" if verdict == "fail" else "refused" if verdict.startswith("refused") else "skipped")] += count
for direction in ("read", "write"):
    print(
        f"{direction}: {totals[(direction, 'pass')]} pass, {totals[(direction, 'fail')]} fail, "
        f"{totals[(direction, 'refused')]} refused, {totals[(direction, 'skipped')]} GDAL cannot write"
    )
epsg_count = sum(1 for record in records if record["kind"] != "hand-written")
if not records:
    sys.exit("PROOF FAIL: no inputs")
if failures:
    sys.exit(f"PROOF FAIL: {totals[('read', 'fail')]} reads and {totals[('write', 'fail')]} writes differ from GDAL")
print(
    f"PROOF PASS: {epsg_count} EPSG CRSs and {len(SYNTHETIC)} hand-written grid mappings read as GDAL 3.12.4 reads them "
    f"without crs_wkt, and write the attributes GDAL writes, outside the listed refusals"
)
