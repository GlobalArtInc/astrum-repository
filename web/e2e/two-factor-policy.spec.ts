import type { Page } from '@playwright/test';
import { expect, signIn, test } from './fixtures';
import { shootWhenAsked } from './rules';
import { expectClosed, expectNoTiles, signInWithout } from './security-areas';
import { AdminApi, signInAs, signOut, stranger, toast } from './security-support';

const PASSWORD = 'staff-password';
const POLICY = '/service/rest/v1/security/two-factor';

interface RequiredFor {
  everyone: boolean;
  administrators: boolean;
  roles: string[];
}

interface Policy {
  required: RequiredFor;
  graceDays: number;
}

async function setGracePeriod(page: Page, days: number): Promise<void> {
  await page.getByRole('spinbutton', { name: /^Grace period in days/ }).fill(String(days));
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(toast(page, 'The two-factor policy is saved')).toBeVisible();
}

test('a required second factor warns during the grace period and then limits the session', async ({
  page,
  browser,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server);
  await admin.role('e2e-staff', ['as-search-read']);
  await admin.user('e2e-worker', PASSWORD, ['e2e-staff']);
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/settings');
  await page.getByRole('link', { name: /^Two-factor authentication/ }).click();
  await page.getByRole('button', { name: 'Roles', exact: true }).click();
  await page.getByRole('option', { name: 'e2e-staff', exact: true }).click();
  await page.keyboard.press('Escape');
  await setGracePeriod(page, 7);
  expect(await admin.get<Policy>(POLICY)).toMatchObject({
    required: { everyone: false, administrators: false, roles: ['e2e-staff'] },
    graceDays: 7,
  });
  await shootWhenAsked(page, 'two-factor-policy', page.getByRole('button', { name: 'Roles', exact: true }));

  const worker = await stranger(browser, server.url);
  await signInAs(worker.page, 'e2e-worker', PASSWORD);
  await expect(worker.page.getByText(/^Set up two-factor authentication before [^.]{6,30}\.$/)).toBeVisible();
  await worker.page.getByRole('link', { name: 'Open security settings' }).click();
  await expect(worker.page).toHaveURL(/\/user\/security$/);
  await expect(
    worker.page.getByText(/Your administrator requires a second factor for this account\./),
  ).toBeVisible();
  await worker.page.goto('/search');
  await expect(worker.page.getByRole('heading', { level: 1, name: 'Search' })).toBeVisible();
  await signOut(worker.page);

  await page.reload();
  await setGracePeriod(page, 0);
  await worker.page.goto('/login');
  await signIn(worker.page, PASSWORD, 'e2e-worker');
  await expect(worker.page).toHaveURL(/\/user\/security$/);
  await expect(
    worker.page.getByText('Your session is limited until you set up an authenticator app.'),
  ).toBeVisible();
  await expect(worker.page.getByRole('button', { name: 'Set Up' })).toBeVisible();
  await worker.page.goto('/search');
  await expect(worker.page).toHaveURL(/\/user\/security$/);
  await worker.context.close();
});

test('a user without administration rights sees no two-factor tile and cannot open the page', async ({
  page,
  request,
  server,
}) => {
  await signInWithout(page, new AdminApi(request, server), 'e2e-no-factor', ['as-settings-read']);
  await expectNoTiles(page, /^Anonymous access/i, [/^Two-factor authentication/]);
  await expectClosed(page, ['/admin/security/two-factor']);
});
