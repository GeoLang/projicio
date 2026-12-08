# proj-agreement

Measures projicio against PROJ's `cs2cs` over everything current in proj.db's EPSG data. Each case runs at five points inside its area of use.

Needs PROJ's `cs2cs` and `projinfo` on the path, with the grids you want PROJ to use installed. Python standard library only.

```sh
cargo build --release --example transform_batch -p projicio-core
python3 tools/proj-agreement/compare.py --projicio-bin target/release/examples/transform_batch --out /tmp/proj-agreement
```

`--proj-data /usr/share/proj` passes that directory to the batch binary, which registers each candidate operation's grids found there, so projicio runs on the grids cs2cs reads. Without it projicio has no grids.

## Scores

The full scope has two parts:

- from EPSG:4326 to every current EPSG CRS of every kind (geographic 2D and 3D, geocentric, projected, vertical, compound, engineering), from EPSG:4979 where the target has a height
- every current EPSG operation, from its source CRS to its target CRS

A case passes when, at every point, projicio's answer is within 1 cm of cs2cs's, or both refuse. The distance counts the height where the target has one, is the 3D distance for a geocentric target and the height alone for a vertical target. projicio answering where PROJ refuses fails, and so does refusing where PROJ answers.

Two sub-scores are computed the same way as before the full scope, so their history stays comparable. They report the share of cases within 1 mm, 1 cm, 10 cm and 1 m:

- from EPSG:4326 to every current EPSG geographic 2D and projected CRS
- every current EPSG operation between two geographic 2D CRSs

`summary.txt` has the full scope, both parts broken down by CRS kind, operation method, datum, the datum step PROJ ranks best, and failure reason, then the sub-scores. `crs.tsv` and `operations.tsv` have one row per full-scope case, `from-wgs84.tsv` and `pairs.tsv` one per sub-score case.

## Inputs

A case with a dynamic CRS (a datum with a frame reference epoch) or a time-dependent operation carries the coordinate epoch 2025.0, passed to cs2cs as the fourth input column. Time-dependent operations are the time-dependent and time-specific Helmert methods, velocity grids, point motion, deformation models, and concatenated operations with one of these as a step.

The source height is 100 in the source CRS's height unit, or 0 where only the target has a height. Points in a projected source CRS come from cs2cs between its base geographic CRS and the CRS, points in a geocentric CRS from its ellipsoid, and points in an engineering CRS from cs2cs from the operation's target CRS.

## Batch contract

`transform_batch` reads one line per point and answers one line per point:

```
from to c1 c2 [c3 [epoch]]
```

The answer is `error <reason>` or as many values as coordinates came in. `from` and `to` are CRS strings such as `EPSG:4326`. c1 and c2 are easting before northing, longitude before latitude in degrees, each axis signed as the CRS defines it. c3 is the height in the CRS's height unit, and for a geocentric CRS c1 c2 c3 are X Y Z. For a vertical CRS c1 c2 are the point's longitude and latitude in degrees, and only c3 is compared. A case with an epoch always sends c3, 0 where the source has no height, and the third value back is compared only where the target has a height. A line with an epoch builds its operations with `at_epoch`. Both examples convert lines with c3 and with an epoch, and answer the converted height as the third value. A NaN in a compared value fails the case. `transform_batch` refuses only where `Transform` raises. It converts c1 and c2 to the CRS's own angular unit and to the axis order `Transform` takes, PROJ's `normalizeForVisualization` order, and converts the answer back. Either takes an optional grid directory as its first argument.

## Refusals

PROJ refuses a point when cs2cs exits non-zero, which happens when PROJ builds no operation for the pair, or prints `*` or `inf` for it. projicio refuses a point with an `error` line.

cs2cs 9.9.0 refuses a vertical source or target CRS outright when PROJ has more than one candidate operation for the pair, so many cases touching a vertical CRS pass only when projicio refuses too. An operation case measures the operation cs2cs picks between the two CRSs, which is not always the operation under test. A point motion operation has the same source and target CRS, and with one epoch cs2cs answers the input unchanged.

## Known divergences

`known_divergences.tsv` lists cases where a PROJ 9.9.0 defect makes cs2cs refuse or run another operation and projicio answers, each with the failure it shows, the error cs2cs prints or the operation it runs, and the defect behind it. Such a case counts neither as passing nor as failing: `summary.txt` leaves it out of each share and lists it on its own line with its reason, and `crs.tsv` and `operations.tsv` mark it `known divergence`. A listed case that fails any other way, or passes, counts as usual.

`deliberate_differences.tsv` lists, for the identify, proj-strings and operations-by-code proofs, the cases where projicio gives the right answer and PROJ 9.9.0 does not. Those proofs read it from `PROJICIO_DELIBERATE_DIFFERENCES` and count a listed case as passing.

The cases listed today come from these defects:

- PROJ writes a Vertical Offset as `geogoffset`, or the vgridshift of the second step of EPSG:11505, after the steps back to degrees, and its pipeline check stops with "Mismatched units between step 4 and 5": EPSG:4979 to Kumul 34, Kiunga, POM96, POM08 and GHA height, and EPSG:11505.
- PROJ raises "Unimplemented" for Geographic3D to Depth (gtx): EPSG:12217 and 12219, EPSG:4979 to LAT-NLD and MSL-NLD depth, and the four compound CRSs on them, where cs2cs runs the ballpark.
- PROJ raises "Unimplemented" for the time-specific Helmerts, which projicio runs where the case gives no coordinate epoch: the ETRS89-DNK CRSs from WGS 84, through WGS 84 to ETRS89 (2) at points outside the area of the other operation.
