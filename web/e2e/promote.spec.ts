import type { APIRequestContext, Page } from '@playwright/test';
import { AdminApi } from './admin-api';
import { adminFetch, deployMaven, put } from './browse-seed';
import { expect, type Server, test } from './fixtures';
import { captureScreen, SCREEN_RULES } from './rules';
import { choose, AdminApi as SecurityApi, signInAs } from './security-support';

const SOURCE = 'promo-stage';
const TARGET = 'promo-release';

async function ensureRepositories(request: APIRequestContext, server: Server): Promise<void> {
  const admin = new AdminApi(request, server.url, server.adminPassword);
  for (const name of [SOURCE, TARGET]) {
    if ((await admin.status(`/v1/repositories/${name}`)) === 404) {
      await admin.createRepository('maven', 'hosted', {
        name,
        online: true,
        storage: { blobStoreName: 'default', strictContentTypeValidation: false, writePolicy: 'ALLOW' },
        maven: { versionPolicy: 'MIXED', layoutPolicy: 'STRICT', contentDisposition: 'ATTACHMENT' },
      });
    }
  }
}

async function stage(request: APIRequestContext, server: Server, artifact: string) {
  await ensureRepositories(request, server);
  const call = adminFetch(server.url, server.adminPassword);
  await deployMaven(call, SOURCE, 'org.acme', artifact, '1.0.0');
  const jar = `org/acme/${artifact}/1.0.0/${artifact}-1.0.0.jar`;
  return {
    call,
    jar,
    componentPage: `/search/component/${encodeURIComponent(`maven2:org.acme:${artifact}`)}`,
    status: async (repository: string) => (await call(`/repository/${repository}/${jar}`)).status,
  };
}

function repositoryRow(page: Page, name: string) {
  return page
    .getByRole('table', { name: 'Repositories' })
    .getByRole('row')
    .filter({ has: page.getByRole('rowheader', { name, exact: true }) });
}

async function openPromotion(page: Page, componentPage: string) {
  await page.goto(componentPage);
  await page
    .getByRole('navigation', { name: 'Component sections' })
    .getByRole('link', { name: /^Repositories/ })
    .click();
  await repositoryRow(page, SOURCE).getByRole('button', { name: 'Promote' }).click();
  const dialog = page.getByRole('dialog', { name: `Promote from ${SOURCE}` });
  await choose(page, 'Target repository', TARGET);
  return dialog;
}

test('a component is previewed and then copied to another repository', async ({ page, request, server }) => {
  const component = await stage(request, server, 'promo-copy');
  await signInAs(page, 'admin', server.adminPassword);
  const dialog = await openPromotion(page, component.componentPage);

  await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
  const preview = dialog.getByRole('table', { name: 'Preview: nothing was written' });
  await expect(preview.getByRole('cell', { name: 'Copied', exact: true })).toBeVisible();
  expect(await component.status(TARGET)).toBe(404);
  await captureScreen(page, 'promote-dialog', SCREEN_RULES);

  await dialog.getByRole('button', { name: 'Promote', exact: true }).click();
  const results = dialog.getByRole('table', { name: 'Results' });
  await expect(results.getByRole('cell', { name: 'Copied', exact: true })).toBeVisible();
  expect(await component.status(TARGET)).toBe(200);
  expect(await component.status(SOURCE)).toBe(200);
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
  await page.reload();
  await expect(repositoryRow(page, SOURCE)).toBeVisible();
  await expect(repositoryRow(page, TARGET)).toBeVisible();
});

test('a move needs a preview first and removes the source', async ({ page, request, server }) => {
  const component = await stage(request, server, 'promo-move');
  await signInAs(page, 'admin', server.adminPassword);
  const dialog = await openPromotion(page, component.componentPage);

  await dialog.getByRole('checkbox', { name: /^Move/ }).click();
  const promote = dialog.getByRole('button', { name: 'Promote', exact: true });
  await expect(promote).toBeDisabled();
  await expect(dialog.getByText(/run Preview with these settings first/)).toBeVisible();
  await dialog.getByRole('button', { name: 'Preview', exact: true }).click();
  await expect(dialog.getByRole('table', { name: 'Preview: nothing was written' })).toBeVisible();
  expect(await component.status(SOURCE)).toBe(200);
  await promote.click();
  await expect(
    dialog.getByRole('table', { name: 'Results' }).getByRole('cell', { name: 'Copied', exact: true }),
  ).toBeVisible();
  expect(await component.status(TARGET)).toBe(200);
  expect(await component.status(SOURCE)).toBe(404);
});

test('different content in the target is reported and kept', async ({ page, request, server }) => {
  const component = await stage(request, server, 'promo-conflict');
  await deployMaven(component.call, TARGET, 'org.acme', 'promo-conflict', '1.0.0');
  await put(
    component.call,
    `/repository/${TARGET}/${component.jar}`,
    'PK\u0003\u0004 other content',
    'application/java-archive',
  );
  await signInAs(page, 'admin', server.adminPassword);
  const dialog = await openPromotion(page, component.componentPage);

  await dialog.getByRole('button', { name: 'Promote', exact: true }).click();
  await expect(
    dialog.getByRole('table', { name: 'Results' }).getByRole('cell', { name: 'Conflict', exact: true }),
  ).toBeVisible();
  const kept = await component.call(`/repository/${TARGET}/${component.jar}`);
  expect(await kept.text()).toBe('PK\u0003\u0004 other content');
});

test('a user without the rights is offered no promotion and no component page', async ({
  browser,
  page,
  request,
  server,
}) => {
  const component = await stage(request, server, 'promo-denied');
  const admin = new SecurityApi(request, server);
  const reading = [SOURCE, TARGET].flatMap((name) => [
    `as-repository-view-maven2-${name}-browse`,
    `as-repository-view-maven2-${name}-read`,
  ]);
  await admin.role('promo-reader', ['as-search-read', ...reading]);
  await admin.role('promo-nosearch', reading);
  await admin.user('promo-viewer', 'viewer-pass-1', ['promo-reader']);
  await admin.user('promo-stranger', 'stranger-pass-1', ['promo-nosearch']);

  await signInAs(page, 'promo-viewer', 'viewer-pass-1');
  await page.goto(`${component.componentPage}/repos`);
  await expect(repositoryRow(page, SOURCE)).toBeVisible();
  await page.waitForLoadState('networkidle');
  await expect(page.getByRole('button', { name: 'Promote' })).toHaveCount(0);

  const context = await browser.newContext({ baseURL: server.url });
  try {
    const stranger = await context.newPage();
    await signInAs(stranger, 'promo-stranger', 'stranger-pass-1');
    await stranger.goto(`${component.componentPage}/repos`);
    await expect(
      stranger.getByRole('heading', { level: 1, name: 'You cannot open this page' }),
    ).toBeVisible();
  } finally {
    await context.close();
  }
});
