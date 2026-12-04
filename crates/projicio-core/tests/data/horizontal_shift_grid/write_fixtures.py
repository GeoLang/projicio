import math
import struct
import sys
import zlib
from pathlib import Path


def ntv2_record(order, label, value):
    if isinstance(value, bytes):
        return label.ljust(8).encode() + value.ljust(8)
    if isinstance(value, int):
        return label.ljust(8).encode() + struct.pack(order + "i4x", value)
    return label.ljust(8).encode() + struct.pack(order + "d", value)


def ntv2_subgrid(name, parent, south, north, west, east, step, shift):
    # ntv2 counts longitude positive west, in arc-seconds, and stores each row east to west
    rows = round((north - south) / step) + 1
    columns = round((east - west) / step) + 1
    header = b"".join(
        [
            ntv2_record("<", "SUB_NAME", name.ljust(8).encode()),
            ntv2_record("<", "PARENT", parent.ljust(8).encode()),
            ntv2_record("<", "CREATED", b"20261127"),
            ntv2_record("<", "UPDATED", b"20261127"),
            ntv2_record("<", "S_LAT", south * 3600.0),
            ntv2_record("<", "N_LAT", north * 3600.0),
            ntv2_record("<", "E_LONG", -east * 3600.0),
            ntv2_record("<", "W_LONG", -west * 3600.0),
            ntv2_record("<", "LAT_INC", step * 3600.0),
            ntv2_record("<", "LONG_INC", step * 3600.0),
            ntv2_record("<", "GS_COUNT", rows * columns),
        ]
    )
    nodes = b""
    for row in range(rows):
        latitude = south + row * step
        for column in reversed(range(columns)):
            longitude = west + column * step
            latitude_shift, longitude_shift_east = shift(longitude, latitude)
            nodes += struct.pack("<4f", latitude_shift, -longitude_shift_east, 0.0, 0.0)
    return header + nodes


def parent_shift(longitude, latitude):
    return (
        1.5 + 0.4 * math.sin(math.radians(60.0 * longitude)) * latitude / 46.0,
        2.0 - 0.3 * math.cos(math.radians(80.0 * latitude)) + 0.05 * longitude * longitude,
    )


def child_shift(longitude, latitude):
    latitude_shift, longitude_shift = parent_shift(longitude, latitude)
    return (
        latitude_shift + 0.7 + 0.2 * math.sin(math.radians(150.0 * longitude)),
        longitude_shift - 0.6 + 0.15 * math.cos(math.radians(120.0 * latitude)),
    )


def ntv2_with_subgrid():
    overview = b"".join(
        [
            ntv2_record("<", "NUM_OREC", 11),
            ntv2_record("<", "NUM_SREC", 11),
            ntv2_record("<", "NUM_FILE", 2),
            ntv2_record("<", "GS_TYPE", b"SECONDS"),
            ntv2_record("<", "VERSION", b"NTv2.0"),
            ntv2_record("<", "SYSTEM_F", b"TEST"),
            ntv2_record("<", "SYSTEM_T", b"TEST"),
            ntv2_record("<", "MAJOR_F", 6378137.0),
            ntv2_record("<", "MINOR_F", 6356752.314),
            ntv2_record("<", "MAJOR_T", 6378137.0),
            ntv2_record("<", "MINOR_T", 6356752.314),
        ]
    )
    parent = ntv2_subgrid("PARENT", "NONE", 45.0, 47.0, 1.0, 4.0, 0.5, parent_shift)
    child = ntv2_subgrid("CHILD", "PARENT", 45.5, 46.5, 2.0, 3.0, 0.25, child_shift)
    return overview + parent + child + b"END     " + bytes(8)


def ntv1(south, north, west, east, step, shift):
    # ntv1 is big-endian, in degrees for the header and arc-seconds for the shifts
    def record(label, value):
        if isinstance(value, bytes):
            return label.ljust(8).encode() + value.ljust(8)
        return label.ljust(8).encode() + struct.pack(">d", value)

    header = b"".join(
        [
            b"HEADER  " + struct.pack(">i4x", 12),
            record("S LAT", south),
            record("N LAT", north),
            record("E LONG", -east),
            record("W LONG", -west),
            record("N GRID", step),
            record("W GRID", step),
            record("TYPE", b"SECONDS"),
            record("FROM", b"NAD27"),
            record("TO", b"NAD83"),
            bytes(32),
        ]
    )
    rows = round((north - south) / step) + 1
    columns = round((east - west) / step) + 1
    nodes = b""
    for row in range(rows):
        latitude = south + row * step
        for column in reversed(range(columns)):
            longitude = west + column * step
            latitude_shift, longitude_shift_east = shift(longitude, latitude)
            nodes += struct.pack(">2d", latitude_shift, -longitude_shift_east)
    return header + nodes


TIFF_ASCII = 2
TIFF_SHORT = 3
TIFF_LONG = 4
TIFF_DOUBLE = 12
TIFF_TYPE_CODES = {TIFF_ASCII: "s", TIFF_SHORT: "H", TIFF_LONG: "I", TIFF_DOUBLE: "d"}

# struct code: tiff BitsPerSample and SampleFormat
SAMPLE_LAYOUTS = {"f": (32, 3), "h": (16, 2), "B": (8, 1)}


def gdal_metadata(items):
    lines = ["<GDALMetadata>"]
    for name, sample, role, value in items:
        attributes = f'name="{name}"'
        if sample is not None:
            attributes += f' sample="{sample}"'
        if role is not None:
            attributes += f' role="{role}"'
        lines.append(f"  <Item {attributes}>{value}</Item>")
    lines.append("</GDALMetadata>")
    return "\n".join(lines) + "\n"


def tiff_value_bytes(kind, values):
    if kind == TIFF_ASCII:
        return values.encode() + b"\0"
    return struct.pack(f"<{len(values)}{TIFF_TYPE_CODES[kind]}", *values)


def geotiff_raster_entries(raster, out):
    # appends the raster's pixels to out and returns its ifd entries
    code = raster.get("sample", "f")
    bits, sample_format = SAMPLE_LAYOUTS[code]
    bands = raster["bands"]
    rows = len(bands[0])
    columns = len(bands[0][0])
    tile = raster.get("tile")
    block_columns = tile or columns
    block_rows = tile or rows
    pixels = []
    for row in range(block_rows):
        for column in range(block_columns):
            for band in bands:
                inside = row < rows and column < columns
                pixels.append(band[row][column] if inside else 0)
    block = struct.pack(f"<{len(pixels)}{code}", *pixels)
    # tiff Compression 8 is a zlib stream
    compression = 8 if tile else 1
    if tile:
        block = zlib.compress(block)
    block_offset = len(out)
    out += block
    entries = [
        (256, TIFF_LONG, [columns]),
        (257, TIFF_LONG, [rows]),
        (258, TIFF_SHORT, [bits] * len(bands)),
        (259, TIFF_SHORT, [compression]),
        (262, TIFF_SHORT, [1]),
        (277, TIFF_SHORT, [len(bands)]),
        (284, TIFF_SHORT, [1]),
        (338, TIFF_SHORT, [0] * (len(bands) - 1)),
        (339, TIFF_SHORT, [sample_format] * len(bands)),
    ]
    if tile:
        entries += [
            (322, TIFF_LONG, [tile]),
            (323, TIFF_LONG, [tile]),
            (324, TIFF_LONG, [block_offset]),
            (325, TIFF_LONG, [len(block)]),
        ]
    else:
        entries += [
            (273, TIFF_LONG, [block_offset]),
            (278, TIFF_LONG, [rows]),
            (279, TIFF_LONG, [len(block)]),
        ]
    if "matrix" in raster:
        entries.append((34264, TIFF_DOUBLE, raster["matrix"]))
    elif "corner" in raster:
        west, north, resolution = raster["corner"]
        entries.append((33550, TIFF_DOUBLE, [resolution, resolution, 0.0]))
        entries.append((33922, TIFF_DOUBLE, [0.0, 0.0, 0.0, west, north, 0.0]))
    # geotiff keys 1.1.0: GTModelTypeGeoKey geographic, GTRasterTypeGeoKey 1 area or 2 point
    raster_type = 1 if raster.get("pixel_is_area") else 2
    entries.append((34735, TIFF_SHORT, [1, 1, 0, 2, 1024, 0, 1, 2, 1025, 0, 1, raster_type]))
    if raster.get("metadata"):
        entries.append((42112, TIFF_ASCII, gdal_metadata(raster["metadata"])))
    if "nodata" in raster:
        entries.append((42113, TIFF_ASCII, raster["nodata"]))
    return [entry for entry in entries if entry[2]]


def geotiff(rasters):
    # classic little-endian tiff, the pixels and long values of each ifd written before it
    out = bytearray(b"II*\0\0\0\0\0")
    next_ifd_pointer = 4
    for raster in rasters:
        fields = []
        for tag, kind, values in sorted(geotiff_raster_entries(raster, out)):
            value = tiff_value_bytes(kind, values)
            count = len(value) if kind == TIFF_ASCII else len(values)
            if len(value) <= 4:
                field = value.ljust(4, b"\0")
            else:
                # tiff starts values and ifds on a word boundary
                if len(out) % 2:
                    out += b"\0"
                field = struct.pack("<I", len(out))
                out += value
            fields.append(struct.pack("<HHI", tag, kind, count) + field)
        if len(out) % 2:
            out += b"\0"
        out[next_ifd_pointer : next_ifd_pointer + 4] = struct.pack("<I", len(out))
        out += struct.pack("<H", len(fields)) + b"".join(fields)
        next_ifd_pointer = len(out)
        out += bytes(4)
    return bytes(out)


def node_bands(columns, rows, position, values):
    # one list of stored rows per band, values(longitude, latitude) giving every band at a node
    nodes = [
        [values(*position(column, row)) for column in range(columns)] for row in range(rows)
    ]
    band_count = len(nodes[0][0])
    return [[[node[band] for node in row] for row in nodes] for band in range(band_count)]


def top_down(west, north, step):
    return lambda column, row: (west + column * step, north - row * step)


def shift_description(unit):
    return [
        ("DESCRIPTION", 0, "description", "latitude_offset"),
        ("UNITTYPE", 0, "unittype", unit),
        ("DESCRIPTION", 1, "description", "longitude_offset"),
        ("UNITTYPE", 1, "unittype", unit),
    ]


# 7 by 5 nodes from longitude 1 to 4 and latitude 45 to 47
PARENT_AREA = (1.0, 47.0, 0.5, 7, 5)
# 5 by 5 nodes from longitude 2 to 3 and latitude 45.5 to 46.5, inside PARENT_AREA
CHILD_AREA = (2.0, 46.5, 0.25, 5, 5)


def shift_raster(area, shift, metadata):
    west, north, step, columns, rows = area
    return {
        "bands": node_bands(columns, rows, top_down(west, north, step), shift),
        "corner": (west, north, step),
        "metadata": metadata,
    }


def unnamed_subgrid():
    # no grid_name, so grids.cpp nests the second ifd by its extent
    return geotiff(
        [
            shift_raster(PARENT_AREA, parent_shift, shift_description("arc-second")),
            shift_raster(CHILD_AREA, child_shift, shift_description("arc-second")),
        ]
    )


def named(metadata, grid_name, parent_grid_name=None):
    items = [("grid_name", None, None, grid_name)]
    if parent_grid_name:
        items.append(("parent_grid_name", None, None, parent_grid_name))
    return metadata + items


def unreadable_ifd(area):
    # grids.cpp GTiffDataset::nextGrid reads no 8 bit samples
    west, north, step, columns, rows = area
    return {
        "bands": [[[1] * columns for _ in range(rows)]] * 2,
        "corner": (west, north, step),
        "sample": "B",
    }


def unreadable_second_ifd():
    # PROJ stops at the 8 bit ifd and never reads the named child after it
    return geotiff(
        [
            shift_raster(
                PARENT_AREA, parent_shift, named(shift_description("arc-second"), "PARENT")
            ),
            unreadable_ifd(CHILD_AREA),
            shift_raster(
                CHILD_AREA,
                child_shift,
                named(shift_description("arc-second"), "CHILD", "PARENT"),
            ),
        ]
    )


def ungeoreferenced_second_ifd():
    # geotiff-reader refuses the ifd with no georeferencing, and PROJ stops at it and never reads the named child after it
    ungeoreferenced = shift_raster(CHILD_AREA, child_shift, shift_description("arc-second"))
    del ungeoreferenced["corner"]
    return geotiff(
        [
            shift_raster(
                PARENT_AREA, parent_shift, named(shift_description("arc-second"), "PARENT")
            ),
            ungeoreferenced,
            shift_raster(
                CHILD_AREA,
                child_shift,
                named(shift_description("arc-second"), "CHILD", "PARENT"),
            ),
        ]
    )


def unreadable_first_ifd():
    return geotiff(
        [
            unreadable_ifd(PARENT_AREA),
            shift_raster(PARENT_AREA, parent_shift, shift_description("arc-second")),
        ]
    )


def pixel_is_area():
    # geotiff PixelIsArea ties the corner of the first pixel, half a step before its node
    west, north, step, columns, rows = PARENT_AREA
    raster = shift_raster(PARENT_AREA, parent_shift, shift_description("arc-second"))
    raster["corner"] = (west - step / 2, north + step / 2, step)
    raster["pixel_is_area"] = True
    return geotiff([raster])


def bottom_up():
    # a ModelTransformation with a positive y scale stores the south row first
    west, north, step, columns, rows = PARENT_AREA
    south = north - step * (rows - 1)
    bands = node_bands(
        columns, rows, lambda column, row: (west + column * step, south + row * step), parent_shift
    )
    matrix = [step, 0.0, 0.0, west, 0.0, step, 0.0, south]
    matrix += [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
    return geotiff(
        [{"bands": bands, "matrix": matrix, "metadata": shift_description("arc-second")}]
    )


# gdal scale and offset per band, latitude then longitude
STORED_SCALES = [(0.001, 1.0), (0.002, 2.0)]


def scaled_and_offset():
    def stored(longitude, latitude):
        return [
            round((value - offset) / scale)
            for value, (scale, offset) in zip(parent_shift(longitude, latitude), STORED_SCALES)
        ]

    metadata = shift_description("arc-second")
    for band, (scale, offset) in enumerate(STORED_SCALES):
        metadata += [("OFFSET", band, "offset", offset), ("SCALE", band, "scale", scale)]
    raster = shift_raster(PARENT_AREA, stored, metadata)
    raster["sample"] = "h"
    return geotiff([raster])


def west_positive():
    def shift(longitude, latitude):
        latitude_shift, east_shift = parent_shift(longitude, latitude)
        return latitude_shift, -east_shift

    metadata = shift_description("arc-second") + [("positive_value", 1, None, "west")]
    return geotiff([shift_raster(PARENT_AREA, shift, metadata)])


def in_unit(unit, per_arc_second):
    def shift(longitude, latitude):
        return [value * per_arc_second for value in parent_shift(longitude, latitude)]

    return geotiff([shift_raster(PARENT_AREA, shift, shift_description(unit))])


NODATA = -32768.0


def horizontal_offset_metadata(interpolation_method):
    metadata = [("TYPE", None, None, "HORIZONTAL_OFFSET")]
    if interpolation_method:
        metadata.append(("interpolation_method", None, None, interpolation_method))
    return metadata + shift_description("arc-second")


def horizontal_offset_in_degrees():
    # gridshift.cpp reads only arc-second offsets in a geographic grid
    metadata = [("TYPE", None, None, "HORIZONTAL_OFFSET")] + shift_description("degree")
    return geotiff([shift_raster(PARENT_AREA, parent_shift, metadata)])


def with_node(shift, node, value):
    # replaces both shifts at one node, given as longitude and latitude
    def shifted(longitude, latitude):
        if (longitude, latitude) == node:
            return value, value
        return shift(longitude, latitude)

    return shifted


def gridshift_nodata():
    # in strips grids.cpp tests every value for nodata
    shift = with_node(with_node(parent_shift, (2.0, 46.5), NODATA), (3.5, 45.5), math.nan)
    raster = shift_raster(PARENT_AREA, shift, horizontal_offset_metadata(None))
    raster["nodata"] = f"{NODATA:.0f}"
    return geotiff([raster])


# 10 by 6 nodes from longitude 1 to 5.5 and latitude 44.5 to 47
TILED_AREA = (1.0, 47.0, 0.5, 10, 6)


def nan_in_256_tile():
    # grids.cpp GTiffGrid::valuesAt skips the nodata test in 256 by 256 float32 tiles of a grid with no nodata
    raster = shift_raster(
        TILED_AREA,
        with_node(parent_shift, (5.0, 45.0), math.nan),
        horizontal_offset_metadata("biquadratic"),
    )
    raster["tile"] = 256
    return geotiff([raster])


def nan_in_strips():
    raster = shift_raster(
        PARENT_AREA,
        with_node(parent_shift, (3.5, 45.5), math.nan),
        shift_description("arc-second"),
    )
    return geotiff([raster])


def ellipsoidal_height_offset(longitude, latitude):
    # metres, changing by 10 m a degree of longitude and 4 m a degree of latitude
    return 10.0 * longitude + 4.0 * latitude


def height_description(band):
    return [
        ("DESCRIPTION", band, "description", "ellipsoidal_height_offset"),
        ("UNITTYPE", band, "unittype", "metre"),
    ]


def horizontal_offset_with_height():
    # gridshift.cpp applies the height band of a HORIZONTAL_OFFSET grid that has one
    def shift(longitude, latitude):
        return [*parent_shift(longitude, latitude), ellipsoidal_height_offset(longitude, latitude)]

    metadata = horizontal_offset_metadata(None) + height_description(2)
    return geotiff([shift_raster(PARENT_AREA, shift, metadata)])


def separate_height_grid():
    # a constant shift of 0.25 degree north and 0.5 degree east, so the two height lookups of a point land apart
    horizontal = shift_raster(
        PARENT_AREA, lambda longitude, latitude: (900.0, 1800.0), horizontal_offset_metadata(None)
    )
    height = shift_raster(
        PARENT_AREA,
        lambda longitude, latitude: [ellipsoidal_height_offset(longitude, latitude)],
        [("TYPE", None, None, "ELLIPSOIDAL_HEIGHT_OFFSET")] + height_description(0),
    )
    return geotiff([horizontal, height])


def child_shift_with_height(longitude, latitude):
    return (*child_shift(longitude, latitude), 30.0 + 2.0 * longitude - 0.5 * (latitude - 46.0) ** 2)


def mixed_types():
    # grid_name with no parent_grid_name puts each grid at the top level, whatever its extent
    geographic_3d_metadata = (
        [("TYPE", None, None, "GEOGRAPHIC_3D_OFFSET")] + shift_description("arc-second") + height_description(2)
    )
    return geotiff(
        [
            shift_raster(CHILD_AREA, child_shift_with_height, named(geographic_3d_metadata, "GEOGRAPHIC_3D")),
            shift_raster(PARENT_AREA, parent_shift, named(horizontal_offset_metadata(None), "HORIZONTAL")),
        ]
    )


def geocentric_translation(longitude, latitude):
    # metres, varying by tens of metres from one node to the next
    return (
        -168.0 + 40.0 * longitude + 3.0 * latitude,
        -60.0 - 25.0 * latitude + 10.0 * math.sin(math.radians(90.0 * longitude)),
        320.0 + 30.0 * (latitude - 46.0) * (longitude - 2.0),
    )


def varying_geocentric_translation():
    metadata = [("TYPE", None, None, "GEOCENTRIC_TRANSLATION")]
    for band, axis in enumerate("xyz"):
        metadata += [
            ("DESCRIPTION", band, "description", f"{axis}_translation"),
            ("UNITTYPE", band, "unittype", "metre"),
        ]
    # 5 by 5 nodes from longitude 0 to 4 and latitude 44 to 48
    return geotiff([shift_raster((0.0, 48.0, 1.0, 5, 5), geocentric_translation, metadata)])


def main():
    directory = Path(sys.argv[1])
    (directory / "nonlinear_with_subgrid.gsb").write_bytes(ntv2_with_subgrid())
    (directory / "nonlinear_ntv1.dat").write_bytes(
        ntv1(49.0, 50.0, -96.0, -94.5, 0.25, parent_shift)
    )
    geotiffs = {
        "geotiff_unnamed_subgrid.tif": unnamed_subgrid(),
        "geotiff_unreadable_second_ifd.tif": unreadable_second_ifd(),
        "geotiff_ungeoreferenced_second_ifd.tif": ungeoreferenced_second_ifd(),
        "geotiff_unreadable_first_ifd.tif": unreadable_first_ifd(),
        "geotiff_pixel_is_area.tif": pixel_is_area(),
        "geotiff_bottom_up.tif": bottom_up(),
        "geotiff_scale_offset.tif": scaled_and_offset(),
        "geotiff_west_positive.tif": west_positive(),
        "geotiff_degree.tif": in_unit("degree", 1.0 / 3600.0),
        "geotiff_radian.tif": in_unit("radian", math.pi / 648000.0),
        "geotiff_nan_in_strips.tif": nan_in_strips(),
        "gridshift_nodata.tif": gridshift_nodata(),
        "gridshift_nan_in_256_tile.tif": nan_in_256_tile(),
        "gridshift_mixed_types.tif": mixed_types(),
        "geocentric_translation_varying.tif": varying_geocentric_translation(),
        "gridshift_horizontal_offset_with_height.tif": horizontal_offset_with_height(),
        "gridshift_separate_height.tif": separate_height_grid(),
        "gridshift_degree_offsets.tif": horizontal_offset_in_degrees(),
    }
    for name, contents in geotiffs.items():
        (directory / name).write_bytes(contents)


main()
