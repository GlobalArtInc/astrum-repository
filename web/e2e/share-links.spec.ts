import { expect, test } from './fixtures';
import { shootWhenAsked } from './rules';
import { signInWithout } from './security-areas';
import { AdminApi, signInAs, stranger, toast } from './security-support';

const SHARED = '/service/rest/v1/share-links';

interface ShareLink {
  path: string;
  note: string;
}

test('a share link opens without signing in until it is revoked', async ({
  page,
  browser,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server);
  await admin.rawRepository('e2e-shared');
  await admin.putFile('e2e-shared', 'docs/report.txt', 'quarterly numbers');
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/browse/e2e-shared/docs/report.txt');
  await page.getByRole('button', { name: 'Share link', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Create a share link' });
  await dialog.getByRole('textbox', { name: /^Note/ }).fill('for the auditor');
  await dialog.getByRole('button', { name: 'Create link' }).click();
  const link = await dialog.getByText(/^https?:\/\/\S+\/service\/share\/\S+$/).innerText();
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(dialog).toHaveCount(0);

  const outsider = await stranger(browser, server.url);
  const opened = await outsider.context.request.get(link);
  expect(opened.status()).toBe(200);
  expect(await opened.text()).toBe('quarterly numbers');

  await page.goto('/settings');
  await page.getByRole('link', { name: /^Share links/ }).click();
  const row = page.getByRole('row').filter({ hasText: '/docs/report.txt' });
  await expect(row).toContainText('e2e-shared');
  await expect(row).toContainText('for the auditor');
  await expect(row).toContainText('Active');
  await shootWhenAsked(page, 'share-links', row);
  await row.getByRole('button', { name: 'Revoke the link to /docs/report.txt' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Revoke this share link?' });
  await confirm.getByRole('button', { name: 'Revoke' }).click();
  await expect(toast(page, 'The share link to /docs/report.txt is revoked')).toBeVisible();
  await expect(page.getByText(/^No share links yet/)).toBeVisible();
  expect(await admin.get<ShareLink[]>(SHARED)).toEqual([]);
  expect((await outsider.context.request.get(link)).status()).toBe(404);
  await outsider.context.close();
});

test('share links are not offered without the right and not opened without signing in', async ({
  page,
  browser,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server);
  await admin.rawRepository('e2e-unshared');
  await admin.putFile('e2e-unshared', 'docs/plan.txt', 'not to be shared');
  await signInWithout(page, admin, 'e2e-reader', [
    'as-repository-view-*-*-browse',
    'as-repository-view-*-*-read',
  ]);
  await page.goto('/browse/e2e-unshared/docs/plan.txt');
  await expect(page.getByRole('heading', { level: 2, name: 'plan.txt' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Share link', exact: true })).toHaveCount(0);
  await page.goto('/admin/security/share-links');
  await expect(page.getByText(/^No share links yet/)).toBeVisible();
  await expect(page.getByRole('radio', { name: 'Everyone' })).toHaveCount(0);

  await server.setAnonymous(true);
  const outsider = await stranger(browser, server.url);
  await outsider.page.goto('/admin/security/share-links');
  await expect(outsider.page).toHaveURL(/\/login\?returnTo=/);
  await expect(outsider.page.getByRole('button', { name: 'Sign in', exact: true })).toBeVisible();
  await outsider.context.close();
});
