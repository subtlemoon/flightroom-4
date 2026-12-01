// Records 3.x's Develop renderer on each parity case (cases.json) in
// headless Chromium (software WebGPU), into <out dir>/<case>.{json,bin,rgba}.
//
//   node crates/flightroom-engine/parity/record.mjs <data dir> <out dir> [case names...]
//
// <data dir> holds in/<photo>/{info.json,overview.frim} from `fr4 inputs`, and
// photos/ (the RAW files, for exports). 3.x's own code comes from a Flightroom
// checkout: FLIGHTROOM=<path> (default ../Flightroom next to this repo), with
// its npm packages installed.
import { createRequire } from 'node:module';
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_PATH || 'playwright');
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '../../..');
const flightroom = resolve(process.env.FLIGHTROOM || resolve(root, '../Flightroom'));
// Vite from the Flightroom checkout (this repo has no npm packages of its own).
const viteDir = dirname(createRequire(join(flightroom, 'package.json')).resolve('vite/package.json'));
const { createServer } = await import(pathToFileURL(join(viteDir, JSON.parse(readFileSync(join(viteDir, 'package.json'), 'utf8')).exports['.'].import.default || 'dist/node/index.js')).href);
const [data, outDir, ...only] = process.argv.slice(2);
if (!data || !outDir) { console.error('usage: record.mjs <data dir> <out dir> [cases...]'); process.exit(2); }
mkdirSync(outDir, { recursive: true });
const cases = JSON.parse(readFileSync(join(here, 'cases.json'), 'utf8')).filter((c) => !only.length || only.includes(c.name));

// export.js reaches the desktop side through bridge.js: the rig's stand-in instead.
const stubBridge = {
  name: 'fr4-stub-bridge',
  enforce: 'pre',
  resolveId(source, importer) {
    if (source.endsWith('/bridge.js') && importer && importer.replace(/\\/g, '/').endsWith('src/develop/export.js')) return join(here, 'bridge-stub.js');
    return null;
  },
};
const server = await createServer({ root, configFile: false, plugins: [stubBridge], resolve: { alias: [{ find: /^\/@3x\//, replacement: `${join(flightroom, 'src')}/` }] }, logLevel: 'error', server: { port: 5199, strictPort: false, fs: { allow: [root, flightroom] } } });
await server.listen();
const port = server.config.server.port;
const browser = await chromium.launch({ args: ['--enable-unsafe-webgpu', '--enable-features=Vulkan', '--use-angle=swiftshader', '--use-webgpu-adapter=swiftshader', '--disable-gpu-sandbox'] });
const page = await browser.newPage();
page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') console.log('page:', m.text()); });
page.on('pageerror', (e) => console.log('page error:', e.message));
await page.route('**/fr4data/**', (route) => {
  const p = decodeURIComponent(new URL(route.request().url()).pathname.replace(/^\/fr4data\//, ''));
  try { route.fulfill({ body: readFileSync(join(data, p)) }); } catch { route.fulfill({ status: 404 }); }
});
// Parts of the RAW file for exports: `fr4 region` on <data dir>/photos/<photo>.*
const fr4 = process.env.FR4 || resolve(root, 'target/release/fr4');
const photos = join(data, 'photos');
await page.route('**/fr4region/**', (route) => {
  const u = new URL(route.request().url());
  const photo = decodeURIComponent(u.pathname.replace(/^\/fr4region\//, ''));
  const file = readdirSync(photos).find((f) => f.replace(/\.[^.]*$/, '') === photo);
  const q = (k) => u.searchParams.get(k) ?? '0';
  const out = join(outDir, `region-${process.pid}.frim`);
  try {
    execFileSync(fr4, ['region', join(photos, file), q('x'), q('y'), q('w'), q('h'), q('ow'), q('oh'), out]);
    route.fulfill({ body: readFileSync(out) });
  } catch (e) { route.fulfill({ status: 500, body: String(e) }); }
});
await page.route('**/__save/**', (route) => {
  const p = decodeURIComponent(new URL(route.request().url()).pathname.replace(/^\/__save\//, ''));
  writeFileSync(join(outDir, p), route.request().postDataBuffer());
  route.fulfill({ body: 'ok' });
});
await page.goto(`http://localhost:${port}/crates/flightroom-engine/parity/rig.html`);
if (!(await page.evaluate(() => window.rigReady))) throw new Error('no WebGPU in Chromium');
let failed = 0;
for (const c of cases) {
  const t = Date.now();
  try {
    const r = await page.evaluate((c) => (c.export ? window.runExport(c) : window.runCase(c)), c);
    console.log(`${c.name}: ${r.w}x${r.h}, ${r.ops} calls, ${((Date.now() - t) / 1000).toFixed(1)} s`);
  } catch (e) {
    failed++;
    console.log(`${c.name}: FAILED ${e.message}`);
  }
}
await browser.close();
await server.close();
process.exit(failed ? 1 : 0);
