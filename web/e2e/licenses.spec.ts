import { call, ensure, hosted, npmTarball } from './content';
import { expect, type Server, test } from './fixtures';
import { shootWhenAsked } from './rules';
import { expectClosed, expectNoTiles, pick, signInWithout } from './security-areas';
import { AdminApi, signInAs, toast } from './security-support';

const POLICIES = '/service/rest/v1/security/policies';
const REPORT = '/service/rest/v1/security/licenses?repository=e2e-licensed';

interface LicenceItem {
  name: string;
  verdict: string;
}

interface LicencePage {
  items: LicenceItem[];
}

async function publishLicensed(server: Server, name: string, license: string): Promise<void> {
  const data = npmTarball(name, '1.0.0');
  await ensure(
    await call(server, 'PUT', `/repository/e2e-licensed/${name}`, {
      _id: name,
      name,
      'dist-tags': { latest: '1.0.0' },
      versions: { '1.0.0': { name, version: '1.0.0', license, dist: {} } },
      _attachments: {
        [`${name}-1.0.0.tgz`]: {
          content_type: 'application/octet-stream',
          data: data.toString('base64'),
          length: data.length,
        },
      },
    }),
    `publish ${name}`,
  );
}

async function verdict(admin: AdminApi): Promise<string | undefined> {
  return (await admin.get<LicencePage>(REPORT)).items[0]?.verdict;
}

test('licences are listed and judged again when the licence policy changes', async ({
  page,
  request,
  server,
}) => {
  test.setTimeout(180_000);
  const admin = new AdminApi(request, server);
  await admin.send('POST', POLICIES, {
    name: 'e2e-licences',
    licenses: { mode: 'report', list: 'deny', ids: ['GPL-3.0-only'], unknown: 'report' },
  });
  await hosted(server, 'npm', 'e2e-licensed', { policy: { name: 'e2e-licences' } });
  await publishLicensed(server, 'e2e-mit-kit', 'MIT');
  await expect.poll(() => verdict(admin), { timeout: 60_000 }).toBe('pass');

  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/settings');
  await page.getByRole('link', { name: /^Licences/ }).click();
  const table = page.getByRole('table', { name: 'Licences of components' });
  const row = table.getByRole('row').filter({ hasText: 'e2e-mit-kit' });
  await expect(row).toContainText('e2e-licensed');
  await expect(row).toContainText('MIT');
  await expect(row).toContainText('SPDX');
  await expect(row).toContainText('Pass');
  await shootWhenAsked(page, 'licenses', row);
  const filter = page.getByRole('textbox', { name: 'Licence', exact: true });
  await filter.fill('Apache-2.0');
  await expect(page.getByText('No licences match')).toBeVisible();
  await filter.fill('MIT');
  await expect(row).toBeVisible();
  const href = await page.getByRole('link', { name: 'Export CSV' }).getAttribute('href');
  const exported = await page.request.get(href ?? '');
  expect(await exported.text()).toContain('e2e-mit-kit');

  await page.goto('/admin/security/policies/e2e-licences');
  await pick(page, page.getByRole('combobox', { name: 'Mode', exact: true }).nth(1), 'Block');
  await page.getByRole('textbox', { name: /^Licence IDs/ }).fill('MIT');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  const warning = page.getByRole('alertdialog', { name: 'Block downloads?' });
  await warning.getByRole('button', { name: 'Save and Block' }).click();
  await expect(toast(page, 'Policy e2e-licences saved')).toBeVisible();
  await expect.poll(() => verdict(admin), { timeout: 90_000 }).toBe('blocked');

  await page.goto('/admin/security/licenses');
  await expect(row).toContainText('Blocked');
});

test('a user without administration rights sees no licences tile and cannot open the page', async ({
  page,
  request,
  server,
}) => {
  await signInWithout(page, new AdminApi(request, server), 'e2e-no-licences', ['as-selectors-read']);
  await expectNoTiles(page, /^Content selectors/i, [/^Licences/]);
  await expectClosed(page, ['/admin/security/licenses']);
});
