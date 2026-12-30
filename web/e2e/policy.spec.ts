import { generateKeyPairSync } from 'node:crypto';
import { createServer } from 'node:http';
import { npmTarball, zip } from './content';
import { expect, test } from './fixtures';
import { shootWhenAsked } from './rules';
import { expectClosed, expectNoTiles, pick, signInWithout } from './security-areas';
import { AdminApi, basic, choose, signInAs, toast } from './security-support';

const POLICIES = '/service/rest/v1/security/policies';
const EXCEPTIONS = '/service/rest/v1/security/exceptions';
const KEYS = '/service/rest/v1/security/keys';
const DAY = 24 * 60 * 60 * 1000;

interface Rule {
  mode: string;
}

interface VulnerabilityRule extends Rule {
  severity: string | null;
}

interface CooldownRule extends Rule {
  minAgeDays: number;
  exclude: string[];
}

interface SavedPolicy {
  name: string;
  notes: string;
  revision: number;
  vulnerabilities: VulnerabilityRule;
  cooldown: CooldownRule;
}

interface SavedException {
  policy: string | null;
  rule: string;
  advisory: string | null;
  reason: string;
}

interface SavedKey {
  name: string;
  algorithm: string;
  fingerprint: string;
}

interface Upstream {
  url: string;
  close(): Promise<void>;
}

interface Version {
  name: string;
  version: string;
  dist: Dist;
}

interface Dist {
  tarball: string;
}

interface Packument {
  versions: Record<string, Version>;
}

async function startUpstream(name: string, bare: string): Promise<Upstream> {
  let url = '';
  const version = (number: string): Version => ({
    name,
    version: number,
    dist: { tarball: `${url}/${name}/-/${bare}-${number}.tgz` },
  });
  const server = createServer((request, response) => {
    const path = decodeURIComponent(request.url ?? '/');
    if (path === `/${name}`) {
      response.writeHead(200, { 'content-type': 'application/json' }).end(
        JSON.stringify({
          _id: name,
          name,
          'dist-tags': { latest: '2.0.0' },
          versions: { '1.0.0': version('1.0.0'), '2.0.0': version('2.0.0') },
          time: {
            '1.0.0': new Date(Date.now() - 60 * DAY).toISOString(),
            '2.0.0': new Date(Date.now() - 2 * DAY).toISOString(),
          },
        }),
      );
      return;
    }
    const file = /-(\d+\.\d+\.\d+)\.tgz$/.exec(path)?.[1];
    if (file) {
      response.writeHead(200, { 'content-type': 'application/octet-stream' }).end(npmTarball(name, file));
      return;
    }
    response.writeHead(404).end();
  });
  const port = await new Promise<number>((done) => {
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      done(typeof address === 'object' && address ? address.port : 0);
    });
  });
  url = `http://127.0.0.1:${port}`;
  return {
    url,
    close: () =>
      new Promise((done) => {
        server.closeAllConnections();
        server.close(() => done());
      }),
  };
}

test('a content policy is written, asks before it blocks, is changed and deleted', async ({
  page,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server);
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/settings');
  await page.getByRole('link', { name: /^Content Policies/ }).click();
  await page.getByRole('link', { name: 'Create Policy' }).click();
  await page.getByRole('textbox', { name: /^Name/ }).fill('e2e-gate');
  await pick(page, page.getByRole('combobox', { name: 'Mode', exact: true }).first(), 'Block');
  await choose(page, 'Severity threshold', 'High');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  const warning = page.getByRole('alertdialog', { name: 'Block downloads?' });
  await warning.getByRole('button', { name: 'Cancel' }).click();
  await expect(warning).toHaveCount(0);
  expect(await admin.get<SavedPolicy[]>(POLICIES)).toEqual([]);
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await warning.getByRole('button', { name: 'Save and Block' }).click();
  await expect(toast(page, 'Policy e2e-gate created')).toBeVisible();
  await expect(page).toHaveURL(/\/admin\/security\/policies\/e2e-gate$/);
  await expect(page.getByRole('alertdialog')).toHaveCount(0);
  const created = await admin.get<SavedPolicy>(`${POLICIES}/e2e-gate`);
  expect(created.vulnerabilities).toMatchObject({ mode: 'block', severity: 'high' });

  await page.goto('/admin/security/policies');
  await shootWhenAsked(page, 'policies', page.getByRole('button', { name: 'Open e2e-gate' }));
  await page.getByRole('button', { name: 'Open e2e-gate' }).click();
  await expect(page).toHaveURL(/\/admin\/security\/policies\/e2e-gate$/);
  await shootWhenAsked(page, 'policy-edit', page.getByRole('textbox', { name: 'Notes' }));
  await choose(page, 'Severity threshold', 'Critical');
  await page.getByRole('textbox', { name: 'Notes' }).fill('critical only');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(toast(page, 'Policy e2e-gate saved')).toBeVisible();
  const changed = await admin.get<SavedPolicy>(`${POLICIES}/e2e-gate`);
  expect(changed).toMatchObject({ notes: 'critical only', vulnerabilities: { severity: 'critical' } });
  expect(changed.revision).toBeGreaterThan(created.revision);

  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Delete e2e-gate?' });
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(toast(page, 'Policy e2e-gate deleted')).toBeVisible();
  await expect(page).toHaveURL(/\/admin\/security\/policies$/);
  await expect(page.getByText('No content policies yet')).toBeVisible();
  expect(await admin.get<SavedPolicy[]>(POLICIES)).toEqual([]);
});

test('an exception is added to a policy and revoked', async ({ page, request, server }) => {
  const admin = new AdminApi(request, server);
  await admin.send('POST', POLICIES, { name: 'e2e-excepted' });
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/admin/security/policy-exceptions');
  await expect(page.getByText('No policy exceptions')).toBeVisible();
  await page.getByRole('button', { name: 'Add Exception' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add Policy Exception' });
  await choose(page, 'Policy', 'e2e-excepted');
  await dialog.getByRole('textbox', { name: /^Advisory/ }).fill('GHSA-aaaa-bbbb-cccc');
  await dialog.getByRole('textbox', { name: /^Reason/ }).fill('not reachable from our code');
  await dialog.getByRole('button', { name: 'Add Exception' }).click();
  await expect(toast(page, 'Exception added')).toBeVisible();
  const row = page.getByRole('row').filter({ hasText: 'GHSA-aaaa-bbbb-cccc' });
  await expect(row).toContainText('e2e-excepted');
  await expect(row).toContainText('Vulnerability');
  await expect(row).toContainText('not reachable from our code');
  await shootWhenAsked(page, 'policy-exceptions', row);
  expect(await admin.get<SavedException[]>(EXCEPTIONS)).toMatchObject([
    {
      policy: 'e2e-excepted',
      rule: 'vulnerability',
      advisory: 'GHSA-aaaa-bbbb-cccc',
      reason: 'not reachable from our code',
    },
  ]);

  await row.getByRole('button', { name: 'Revoke' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Revoke this exception?' });
  await confirm.getByRole('button', { name: 'Revoke' }).click();
  await expect(toast(page, 'Exception revoked')).toBeVisible();
  await expect(page.getByText('No policy exceptions')).toBeVisible();
  expect(await admin.get<SavedException[]>(EXCEPTIONS)).toEqual([]);
});

test('a release cooldown is set and lists the version it holds back', async ({ page, request, server }) => {
  const admin = new AdminApi(request, server);
  const upstream = await startUpstream('@e2e/fresh-kit', 'fresh-kit');
  try {
    await admin.send('PUT', '/service/rest/v1/security/ssrf-protection', {
      enabled: true,
      allowedIPs: ['127.0.0.1'],
      allowedDomains: [],
    });
    await signInAs(page, 'admin', server.adminPassword);
    await page.goto('/admin/security/policies/create');
    await shootWhenAsked(page, 'policy-create', page.getByRole('textbox', { name: /^Name/ }));
    await page.getByRole('textbox', { name: /^Name/ }).fill('e2e-fresh');
    await pick(page, page.getByRole('combobox', { name: 'Mode', exact: true }).nth(3), 'Block');
    await page.getByRole('spinbutton', { name: /^Minimum age in days/ }).fill('14');
    const excluded = page.getByRole('textbox', { name: 'Excluded packages' });
    await excluded.fill('@internal/*');
    await excluded.press('Enter');
    await expect(page.getByRole('list', { name: 'Excluded packages' })).toContainText('@internal/*');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(toast(page, 'Policy e2e-fresh created')).toBeVisible();
    await expect(page).toHaveURL(/\/admin\/security\/policies\/e2e-fresh$/);
    expect((await admin.get<SavedPolicy>(`${POLICIES}/e2e-fresh`)).cooldown).toEqual({
      mode: 'block',
      minAgeDays: 14,
      exclude: ['@internal/*'],
    });

    await admin.send('POST', '/service/rest/v1/repositories/npm/proxy', {
      name: 'e2e-cooled',
      online: true,
      storage: { blobStoreName: 'default', strictContentTypeValidation: true },
      proxy: { remoteUrl: `${upstream.url}/`, contentMaxAge: 1440, metadataMaxAge: 1440 },
      negativeCache: { enabled: true, timeToLive: 60 },
      httpClient: { blocked: false, autoBlock: false },
      npm: { removeQuarantined: false, removeNonCataloged: false },
      policy: { name: 'e2e-fresh' },
    });
    const document = await admin.get<Packument>('/repository/e2e-cooled/@e2e/fresh-kit');
    expect(Object.keys(document.versions)).toEqual(['1.0.0']);
    const refused = await request.get(
      `${server.url}/repository/e2e-cooled/@e2e/fresh-kit/-/fresh-kit-2.0.0.tgz`,
      { headers: { Authorization: basic('admin', server.adminPassword) } },
    );
    expect(refused.status()).toBe(403);

    await page.goto('/settings');
    await page.getByRole('link', { name: /^Cooldown/ }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Cooldown Waits' })).toBeVisible();
    const row = page.getByRole('row').filter({ hasText: 'fresh-kit' });
    await expect(row).toContainText('e2e-cooled');
    await expect(row).toContainText('2.0.0');
    await expect(row).toContainText('Blocked');
    await shootWhenAsked(page, 'cooldown', row);
  } finally {
    await upstream.close();
  }
});

test('a trusted key is added and kept while a policy uses it', async ({ page, request, server }) => {
  const admin = new AdminApi(request, server);
  const { publicKey } = generateKeyPairSync('ec', {
    namedCurve: 'prime256v1',
    publicKeyEncoding: { type: 'spki', format: 'pem' },
    privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
  });
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/settings');
  await page.getByRole('link', { name: /^Trusted Keys/ }).click();
  await page.getByRole('button', { name: 'Add Key' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add Trusted Key' });
  await dialog.getByRole('textbox', { name: /^Name/ }).fill('e2e-release');
  await dialog.getByRole('textbox', { name: /^Public key/ }).fill(publicKey);
  await dialog.getByRole('button', { name: 'Add Key' }).click();
  await expect(toast(page, 'Trusted key e2e-release added')).toBeVisible();
  const [key] = await admin.get<SavedKey[]>(KEYS);
  const row = page.getByRole('row').filter({ hasText: 'e2e-release' });
  await expect(row).toContainText(key?.algorithm ?? 'no algorithm');
  await expect(row).toContainText(key?.fingerprint ?? 'no fingerprint');
  await shootWhenAsked(page, 'trusted-keys', row);

  await admin.send('POST', POLICIES, {
    name: 'e2e-signed',
    signatures: { mode: 'report', keys: ['e2e-release'] },
  });
  const confirm = page.getByRole('alertdialog', { name: 'Delete e2e-release?' });
  await row.getByRole('button', { name: 'Delete' }).click();
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(toast(page, 'The key was not deleted')).toBeVisible();
  await expect(row).toBeVisible();

  await admin.send('DELETE', `${POLICIES}/e2e-signed`);
  await row.getByRole('button', { name: 'Delete' }).click();
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(toast(page, 'Trusted key e2e-release deleted')).toBeVisible();
  await expect(page.getByText('No trusted keys')).toBeVisible();
  expect(await admin.get<SavedKey[]>(KEYS)).toEqual([]);
});

test('vulnerability data is imported from an archive', async ({ page, server }) => {
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/settings');
  await page.getByRole('link', { name: /^Vulnerability Data/ }).click();
  await expect(page.getByText('No vulnerability data imported yet')).toBeVisible();
  const record = {
    id: 'GHSA-e2e0-aaaa-0001',
    modified: '2026-01-01T00:00:00Z',
    affected: [{ package: { ecosystem: 'npm', name: 'left-pad' }, versions: ['1.0.0'] }],
  };
  await page.getByRole('textbox', { name: /^Ecosystem/ }).fill('npm');
  await page.getByLabel('OSV archive (ZIP)').setInputFiles({
    name: 'npm.zip',
    mimeType: 'application/zip',
    buffer: zip([[`${record.id}.json`, JSON.stringify(record)]]),
  });
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  await expect(page.getByText('Import of npm finished')).toBeVisible();
  await expect(page.getByText('Records: 1', { exact: true })).toBeVisible();
  const row = page.getByRole('row').filter({ hasText: 'npm' });
  await expect(row).toContainText('0 days old');
  await expect(page.getByText('No vulnerability data imported yet')).toHaveCount(0);
  await shootWhenAsked(page, 'vulnerability-data', row);
});

test('a user without policy rights sees no policy tiles and opens none of the pages', async ({
  page,
  request,
  server,
}) => {
  await signInWithout(page, new AdminApi(request, server), 'e2e-no-policy', ['as-selectors-read']);
  await expectNoTiles(page, /^Content selectors/i, [
    /^Content Policies/,
    /^Policy Exceptions/,
    /^Cooldown/,
    /^Trusted Keys/,
    /^Vulnerability Data/,
  ]);
  await expectClosed(page, [
    '/admin/security/policies',
    '/admin/security/policies/create',
    '/admin/security/policy-exceptions',
    '/admin/security/cooldown',
    '/admin/security/trusted-keys',
    '/admin/security/vulnerability-data',
  ]);
});
