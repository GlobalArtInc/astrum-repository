import { cp, rename } from 'node:fs/promises';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const dist = join(root, 'dist');

await rename(join(dist, 'assets', 'index.html'), join(dist, 'index.html'));
await rename(join(dist, '3rdpartylicenses.txt'), join(dist, 'licenses.txt'));
await cp(join(root, 'public'), dist, { recursive: true });
