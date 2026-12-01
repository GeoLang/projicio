import { mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const [playwrightDirectory, packageDirectory, gridDirectory, profileDirectory, ...only] = process.argv.slice(2);
const benchDirectory = path.dirname(fileURLToPath(import.meta.url));
const { chromium } = await import(path.join(playwrightDirectory, 'index.mjs'));
const pairNames = only.length > 0 ? only : ['helmert', 'grid', 'projected', 'wkt'];
const origin = 'https://bench.test';
const contentTypes = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm' };
const topFunctionCount = 15;

function directoryServing(requestPath) {
  if (requestPath.startsWith('/grids/')) {
    return gridDirectory;
  }
  if (requestPath.startsWith('/pkg/')) {
    return packageDirectory;
  }
  return benchDirectory;
}

function selfTimeByFunction(profile) {
  const nodes = new Map(profile.nodes.map((node) => [node.id, node]));
  const totals = new Map();
  profile.samples.forEach((nodeId, index) => {
    const { functionName, url } = nodes.get(nodeId).callFrame;
    const key = `${functionName || '(anonymous)'} ${path.basename(url)}`;
    totals.set(key, (totals.get(key) ?? 0) + profile.timeDeltas[index]);
  });
  const all = [...totals.values()].reduce((sum, value) => sum + value, 0);
  return [...totals.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, topFunctionCount)
    .map(([key, microseconds]) => `${((100 * microseconds) / all).toFixed(1).padStart(5)}%  ${key}`);
}

await mkdir(profileDirectory, { recursive: true });
const browser = await chromium.launch();
const rows = [];
for (const name of pairNames) {
  const page = await browser.newPage();
  // chromium coarsens performance.now to 100 µs unless the page is cross-origin isolated
  await page.route(`${origin}/**`, async (route) => {
    const requestPath = new URL(route.request().url()).pathname;
    const file = path.join(directoryServing(requestPath), path.basename(requestPath));
    await route.fulfill({
      body: await readFile(file),
      contentType: contentTypes[path.extname(file)] ?? 'application/octet-stream',
      headers: { 'Cross-Origin-Opener-Policy': 'same-origin', 'Cross-Origin-Embedder-Policy': 'require-corp' },
    });
  });
  await page.goto(`${origin}/bench.html`);
  await page.waitForFunction(() => typeof window.runBench === 'function');
  if (!(await page.evaluate(() => window.crossOriginIsolated))) {
    throw new Error('the bench page is not cross-origin isolated, timings are coarsened to 100 µs');
  }
  rows.push(await page.evaluate((pairName) => window.runBench(pairName), name));

  const devtools = await page.context().newCDPSession(page);
  await devtools.send('Profiler.enable');
  await devtools.send('Profiler.setSamplingInterval', { interval: 100 });
  await devtools.send('Profiler.start');
  await page.evaluate((pairName) => window.runBench(pairName), name);
  const { profile } = await devtools.send('Profiler.stop');
  const profileFile = path.join(profileDirectory, `${name}.cpuprofile`);
  await writeFile(profileFile, JSON.stringify(profile));
  console.log(`\n${name} self time, ${profileFile}`);
  for (const line of selfTimeByFunction(profile)) {
    console.log(line);
  }
  await page.close();
}
await browser.close();

console.log(`\n${'pair'.padEnd(10)} ${'init ms'.padStart(9)} ${'first new ms'.padStart(13)} ${'repeat new ms'.padStart(14)} ${'ns/pt'.padStart(8)}  first and last output`);
for (const row of rows) {
  console.log(
    `${row.name.padEnd(10)} ${row.initMilliseconds.toFixed(1).padStart(9)} ${row.firstBuildMilliseconds.toFixed(3).padStart(13)} ${row.repeatBuildMilliseconds.toFixed(3).padStart(14)} ${row.nanosecondsPerPoint.toFixed(1).padStart(8)}  ${row.firstOutput.map((value) => value.toFixed(9)).join(' ')} | ${row.lastOutput.map((value) => value.toFixed(9)).join(' ')}`,
  );
}
