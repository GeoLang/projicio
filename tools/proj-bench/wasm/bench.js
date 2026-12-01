import init, { register_grid, transform_coordinates } from './pkg/projicio_wasm.js';

const NAD83_UTM_18N_ESRI_WKT =
  'PROJCS["NAD_1983_UTM_Zone_18N",GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-75.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]';

// proj-bench's main.rs has the same pairs, lattice and repeat counts
const PAIRS = [
  { name: 'helmert', from: 'EPSG:4289', to: 'EPSG:4326', xRange: [3.5, 7.0], yRange: [50.8, 53.4], grids: [] },
  {
    name: 'grid',
    from: 'EPSG:4267',
    to: 'EPSG:4269',
    xRange: [-120.0, -76.0],
    yRange: [33.0, 40.0],
    grids: ['us_noaa_conus.tif', 'us_noaa_nadcon5_nad27_nad83_1986_conus.tif'],
  },
  { name: 'projected', from: 'EPSG:4326', to: 'EPSG:32618', xRange: [-78.0, -72.0], yRange: [35.0, 45.0], grids: [] },
  { name: 'wkt', from: NAD83_UTM_18N_ESRI_WKT, to: 'EPSG:4269', xRange: [300000.0, 700000.0], yRange: [4000000.0, 4800000.0], grids: [] },
];
const LATTICE_SIDE = 500;
const BUILD_REPEATS = 20;
const BATCH_RUNS = 5;

function lattice(pair) {
  const step = ([low, high], index) => low + ((high - low) * index) / (LATTICE_SIDE - 1);
  const flat = new Float64Array(2 * LATTICE_SIDE * LATTICE_SIDE);
  for (let row = 0; row < LATTICE_SIDE; row++) {
    for (let column = 0; column < LATTICE_SIDE; column++) {
      const offset = 2 * (row * LATTICE_SIDE + column);
      flat[offset] = step(pair.xRange, column);
      flat[offset + 1] = step(pair.yRange, row);
    }
  }
  return flat;
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
}

function elapsedMilliseconds(run) {
  const start = performance.now();
  run();
  return performance.now() - start;
}

let initialized = null;

async function initializeOnce(pair) {
  if (initialized) {
    return 0;
  }
  const start = performance.now();
  await init({ module_or_path: './pkg/projicio_wasm_bg.wasm' });
  for (const grid of pair.grids) {
    const response = await fetch(`/grids/${grid}`);
    register_grid(grid, new Uint8Array(await response.arrayBuffer()));
  }
  initialized = pair.name;
  return performance.now() - start;
}

window.runBench = async (name) => {
  const pair = PAIRS.find((candidate) => candidate.name === name);
  if (!pair) {
    throw new Error(`no pair named ${name}`);
  }
  const initMilliseconds = await initializeOnce(pair);
  const points = lattice(pair);
  const onePoint = points.subarray(0, 2);
  const convert = (coordinates) => transform_coordinates(pair.from, pair.to, coordinates);
  const firstBuildMilliseconds = elapsedMilliseconds(() => convert(onePoint));
  const repeatBuildMilliseconds = median(
    Array.from({ length: BUILD_REPEATS }, () => elapsedMilliseconds(() => convert(onePoint))),
  );
  let output = null;
  const batchMilliseconds = median(
    Array.from({ length: BATCH_RUNS }, () =>
      elapsedMilliseconds(() => {
        output = convert(points);
      }),
    ),
  );
  const pointCount = points.length / 2;
  return {
    name,
    initMilliseconds,
    firstBuildMilliseconds,
    repeatBuildMilliseconds,
    // transform_coordinates builds the Transform on every call, so the build is taken off
    nanosecondsPerPoint: ((batchMilliseconds - repeatBuildMilliseconds) * 1e6) / pointCount,
    firstOutput: [output[0], output[1]],
    lastOutput: [output[output.length - 2], output[output.length - 1]],
  };
};
