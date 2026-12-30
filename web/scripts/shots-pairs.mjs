import { readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve, sep } from 'node:path';

const USAGE = 'usage: node scripts/shots-pairs.mjs <react-dir> <angular-dir> [out.html]';
const IMAGE = /\.(png|jpe?g)$/i;
const ENTITIES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

function fail(message) {
  console.error(message);
  process.exit(1);
}

function images(dir) {
  if (!statSync(dir, { throwIfNoEntry: false })?.isDirectory()) {
    fail(`not a directory: ${dir}`);
  }
  return new Set(readdirSync(dir).filter((name) => IMAGE.test(name)));
}

function escapeHtml(text) {
  return text.replace(/[&<>"']/g, (character) => ENTITIES[character]);
}

function address(from, file) {
  return relative(from, file).split(sep).map(encodeURIComponent).join('/');
}

const [reactArgument, angularArgument, outArgument = 'shots-pairs.html'] = process.argv.slice(2);
if (!reactArgument || !angularArgument) {
  fail(USAGE);
}

const out = resolve(outArgument);
const sides = [
  { title: 'React', dir: resolve(reactArgument) },
  { title: 'Angular', dir: resolve(angularArgument) },
].map((side) => ({ ...side, names: images(side.dir) }));
const names = [...new Set(sides.flatMap((side) => [...side.names]))].sort();
if (names.length === 0) {
  fail('no screenshots in either directory');
}

function cell(side, name) {
  if (!side.names.has(name)) {
    return `<figure class="missing"><figcaption>${side.title}</figcaption><p>Missing in ${side.title}</p></figure>`;
  }
  const source = escapeHtml(address(dirname(out), join(side.dir, name)));
  const label = escapeHtml(`${side.title}: ${name}`);
  return `<figure><figcaption>${side.title}</figcaption><a href="${source}"><img src="${source}" alt="${label}" loading="lazy"></a></figure>`;
}

const missing = sides.map((side) => `${names.length - side.names.size} missing in ${side.title}`);
const pairs = names.map(
  (name) =>
    `<section><h2>${escapeHtml(name)}</h2><div>${sides.map((side) => cell(side, name)).join('')}</div></section>`,
);
const summary = `${names.length} screens, ${missing.join(', ')}`;

writeFileSync(
  out,
  `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>React and Angular screenshots</title>
<style>
body { margin: 24px; font: 16px/1.5 system-ui, sans-serif; }
section div { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; align-items: start; }
figure { margin: 0; }
img { max-width: 100%; border: 1px solid #888; }
.missing p { padding: 24px; border: 2px dashed #c00; color: #c00; }
</style>
<h1>React and Angular screenshots</h1>
<p>${summary}</p>
${pairs.join('\n')}
</html>
`,
);
console.log(`${out}: ${summary}`);
