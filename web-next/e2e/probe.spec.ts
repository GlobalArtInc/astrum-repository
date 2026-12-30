import { join } from 'node:path';
import { test as base, expect, type Page, type Response } from '@playwright/test';
import { type Running, startServer } from '../../web/e2e/server';

interface ProbeWindow extends Window {
  cspViolations?: string[];
  Zone?: unknown;
}

interface ProbeFixtures {
  problems: string[];
}

const IMMUTABLE = 'public, max-age=31536000, immutable';
const SHOTS = process.env.ASTRUM_SHOTS_DIR;

const test = base.extend<ProbeFixtures>({
  problems: [
    async ({ page }, use) => {
      const problems: string[] = [];
      page.on('console', (message) => {
        if (message.type() === 'error') {
          problems.push(`console: ${message.text()}`);
        }
      });
      page.on('pageerror', (error) => problems.push(`page error: ${error.message}`));
      page.on('requestfailed', (request) => problems.push(`request failed: ${request.url()}`));
      await page.addInitScript(() => {
        const target: ProbeWindow = window;
        target.cspViolations = [];
        document.addEventListener('securitypolicyviolation', (event) => {
          target.cspViolations?.push(`${event.violatedDirective} ${event.blockedURI}`);
        });
      });
      await use(problems);
      const violations = await page.evaluate(() => (window as ProbeWindow).cspViolations ?? []);
      expect(violations, 'CSP violations').toEqual([]);
      expect(problems, 'errors in the page').toEqual([]);
    },
    { auto: true },
  ],
});

let server: Running | undefined;

test.beforeAll(async () => {
  server = await startServer();
});

test.afterAll(async () => {
  await server?.stop();
});

function address(path: string): string {
  return `${server?.url}${path}`;
}

async function openProbe(page: Page): Promise<void> {
  await page.goto(address('/__probe'));
  await expect(page.getByRole('heading', { level: 1, name: 'Component probe' })).toBeVisible();
}

async function shot(page: Page, name: string): Promise<void> {
  if (SHOTS) {
    await page.screenshot({ path: join(SHOTS, `${name}.png`), animations: 'disabled' });
  }
}

test('the lazy route and the fonts come from /assets/ and are immutable', async ({ page }) => {
  const responses: Response[] = [];
  page.on('response', (response) => responses.push(response));
  const document = await page.goto(address('/'));
  expect(await document?.text()).toContain('<div id="root">');
  await page.waitForLoadState('networkidle');
  const initial = new Set(responses.map((response) => response.url()));

  await page.evaluate(() => {
    history.pushState(null, '', '/__probe');
    dispatchEvent(new PopStateEvent('popstate'));
  });
  await expect(page.getByRole('heading', { level: 1, name: 'Component probe' })).toBeVisible();
  const lazy = () =>
    responses.filter((response) => response.url().endsWith('.js') && !initial.has(response.url()));
  await expect.poll(() => lazy().length, { message: 'a lazy chunk' }).toBeGreaterThan(0);
  const loadedFonts = () =>
    page.evaluate(() =>
      Array.from(window.document.fonts)
        .filter((font) => font.status === 'loaded')
        .map((font) => `${font.family.replaceAll('"', '')} ${font.weight}`),
    );
  await expect
    .poll(loadedFonts)
    .toEqual(expect.arrayContaining(['IBM Plex Sans 400', 'IBM Plex Sans 500', 'IBM Plex Mono 400']));

  const hashed = responses.filter((response) => /\.(js|css|woff2)$/.test(response.url()));
  expect(hashed.filter((response) => response.url().endsWith('.woff2'))).not.toEqual([]);
  for (const response of hashed.filter((found) => !found.url().endsWith('/theme.js'))) {
    expect(new URL(response.url()).pathname, response.url()).toMatch(/^\/assets\//);
    expect(response.status(), response.url()).toBe(200);
    expect(response.headers()['cache-control'], response.url()).toBe(IMMUTABLE);
  }
});

test('a missing asset answers 404', async ({ request }) => {
  const response = await request.get(address('/assets/x.js'));
  expect(response.status()).toBe(404);
});

test('the application runs without zone.js, with its theme and hue', async ({ page }) => {
  await openProbe(page);
  expect(await page.evaluate(() => typeof (window as ProbeWindow).Zone)).toBe('undefined');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  const hue = await page.evaluate(() =>
    getComputedStyle(document.documentElement).getPropertyValue('--phx-hue').trim(),
  );
  expect(hue).toBe('285');
  await shot(page, 'probe');
});

test('the select opens, takes a value and closes', async ({ page }) => {
  await openProbe(page);
  const select = page.getByRole('combobox', { name: 'Fruit' });
  await select.click();
  const list = page.getByRole('listbox');
  await expect(list).toBeVisible();
  await shot(page, 'select');

  await list.getByRole('option', { name: 'Pear' }).click();

  await expect(list).toBeHidden();
  await expect(select).toContainText('Pear');
  await expect(page.getByText('Selected fruit: pear')).toBeVisible();
});

test('the dialog opens, counts and closes', async ({ page }) => {
  await openProbe(page);
  const dialog = page.getByRole('dialog', { name: 'Counter' });
  await page.getByRole('button', { name: 'Open dialog' }).click();
  await expect(dialog).toContainText('Count: 0');

  await dialog.getByRole('button', { name: 'Add one' }).click();

  await expect(dialog).toContainText('Count: 1');
  await expect(page.getByText('Counted: 1')).toBeVisible();
  await shot(page, 'dialog');
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText('Dialog result: done')).toBeVisible();

  await page.getByRole('button', { name: 'Open dialog' }).click();
  await dialog.getByRole('button', { name: 'Close' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText('Dialog result: dismissed')).toBeVisible();
});

test('the confirmation answers yes and no', async ({ page }) => {
  await openProbe(page);
  const confirmation = page.getByRole('alertdialog', { name: 'Delete the probe?' });
  await page.getByRole('button', { name: 'Ask to confirm' }).click();
  await expect(confirmation).toBeVisible();
  await shot(page, 'confirm');

  await confirmation.getByRole('button', { name: 'Delete' }).click();

  await expect(confirmation).toHaveCount(0);
  await expect(page.getByText('Confirm result: confirmed')).toBeVisible();

  await page.getByRole('button', { name: 'Ask to confirm' }).click();
  await confirmation.getByRole('button', { name: 'Cancel' }).click();
  await expect(confirmation).toHaveCount(0);
  await expect(page.getByText('Confirm result: cancelled')).toBeVisible();
});

test('the toast shows, changes and closes', async ({ page }) => {
  await openProbe(page);
  const toast = page.locator('phx-toast');
  await page.getByRole('button', { name: 'Show toast' }).click();
  await expect(toast).toContainText('Saved');

  await page.getByRole('button', { name: 'Update toast' }).click();

  await expect(toast).toContainText('Saved again');
  await shot(page, 'toast');
  await toast.getByRole('button', { name: 'Close' }).click();
  await expect(toast).toHaveCount(0);
  await expect(page.getByText('Toast result: closed by close')).toBeVisible();
});

test('a toast with a timeout leaves by itself', async ({ page }) => {
  await openProbe(page);
  const toast = page.locator('phx-toast');
  await page.getByRole('button', { name: 'Show short toast' }).click();
  await expect(toast).toContainText('Gone soon');

  await expect(toast).toHaveCount(0);
  await expect(page.getByText('Toast result: closed by timeout')).toBeVisible();
});

test('the table sorts and takes a new row', async ({ page }) => {
  await openProbe(page);
  const table = page.getByRole('table', { name: 'Probe packages' });
  const rows = table.getByRole('row');
  await expect(rows).toHaveText([/Package/, /bravo/, /alpha/, /charlie/]);

  await table.getByRole('button', { name: 'Downloads' }).click();
  await expect(rows).toHaveText([/Package/, /charlie/, /bravo/, /alpha/]);
  await expect(page.getByText('Sort: downloads asc')).toBeVisible();

  await table.getByRole('button', { name: 'Downloads' }).click();
  await expect(rows).toHaveText([/Package/, /alpha/, /bravo/, /charlie/]);
  await expect(page.getByText('Sort: downloads desc')).toBeVisible();

  await page.getByRole('button', { name: 'Add package' }).click();
  await expect(rows).toHaveText([/Package/, /alpha/, /delta/, /bravo/, /charlie/]);
  await shot(page, 'table');
});
