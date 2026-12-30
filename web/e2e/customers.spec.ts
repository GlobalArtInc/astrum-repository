import type { Page } from '@playwright/test';
import { AdminApi } from './admin-api';
import { expect, test } from './fixtures';
import { captureScreen, SCREEN_RULES } from './rules';
import { basic, choose, signInAs, toast } from './security-support';

const TOKEN = /^astrum_[A-Za-z0-9]{40}$/;
const FILE = 'release/app.txt';

interface IssuedToken {
  token: string;
}

async function ensureRepository(admin: AdminApi): Promise<void> {
  if ((await admin.status('/v1/repositories/customer-releases')) === 404) {
    await admin.createRepository('raw', 'hosted', {
      name: 'customer-releases',
      online: true,
      storage: { blobStoreName: 'default', strictContentTypeValidation: false, writePolicy: 'ALLOW' },
    });
    await admin.upload('customer-releases', FILE, 'release');
  }
}

async function download(url: string, user: string, token: string): Promise<number> {
  const response = await fetch(`${url}/repository/customer-releases/${FILE}`, {
    headers: { authorization: basic(user, token) },
  });
  return response.status;
}

function tokenRow(page: Page, name: string) {
  return page
    .getByRole('table', { name: 'Tokens of the customer' })
    .getByRole('row')
    .filter({ has: page.getByRole('rowheader', { name, exact: true }) });
}

test('a customer is created with a valid and unused id', async ({ page, server }) => {
  await signInAs(page, 'admin', server.adminPassword);
  await page.getByRole('navigation', { name: 'Main menu' }).getByRole('link', { name: 'Settings' }).click();
  await page.getByRole('link', { name: /^Customers/ }).click();
  await expect(page).toHaveURL(/\/admin\/customers$/);
  await expect(page.getByRole('heading', { level: 1, name: 'Customers' })).toBeVisible();

  await page.getByRole('button', { name: 'Create Customer' }).first().click();
  const dialog = page.getByRole('dialog', { name: 'Create Customer' });
  const id = dialog.getByRole('textbox', { name: 'ID', exact: true });
  await id.fill('Acme Corp');
  await expect(dialog.getByText('Use 1 to 64 lower-case letters, digits and hyphens')).toBeVisible();
  await dialog.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(dialog.getByText('Enter a name')).toBeVisible();
  await id.fill('acme');
  await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('Acme Corp');
  await dialog.getByRole('textbox', { name: 'Reference' }).fill('CONTRACT-7');
  await dialog.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(toast(page, 'Customer acme created')).toBeVisible();

  const table = page.getByRole('table', { name: 'Customers' });
  const row = table.getByRole('row').filter({ hasText: 'CONTRACT-7' });
  await expect(row.getByRole('link', { name: 'Acme Corp' })).toBeVisible();
  await captureScreen(page, 'customers-list', SCREEN_RULES);

  await page.getByRole('button', { name: 'Create Customer' }).first().click();
  await id.fill('acme');
  await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('Second Acme');
  await dialog.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(id).toHaveAttribute('aria-invalid', 'true');
  await expect(dialog).toBeVisible();
});

test('a token is shown once, downloads and stops after it is revoked', async ({ page, request, server }) => {
  const admin = new AdminApi(request, server.url, server.adminPassword);
  await ensureRepository(admin);
  await admin.send('POST', '/v1/customers', { id: 'globex', name: 'Globex', reference: '', note: '' });
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/admin/customers/globex');
  await expect(page.getByRole('heading', { level: 1, name: 'Globex' })).toBeVisible();
  await expect(page.getByText('This customer has no tokens.')).toBeVisible();

  await page.getByRole('button', { name: 'Issue Token' }).click();
  const form = page.getByRole('dialog', { name: 'Issue Token' });
  await form.getByRole('textbox', { name: 'Name', exact: true }).fill('globex-ci');
  await form.getByLabel(/^Owner/).fill('admin');
  await form.getByLabel(/^Repositories/).click();
  await page.getByRole('option', { name: /^customer-releases/ }).click();
  await page.keyboard.press('Escape');
  await choose(page, /^Expires in/, '30 days');
  await form.getByRole('button', { name: 'Issue', exact: true }).click();

  const issued = page.getByRole('dialog', { name: 'Token Issued' });
  await expect(issued.getByText('This token is shown only once')).toBeVisible();
  const value = issued.getByText(TOKEN);
  await expect(value).toBeVisible();
  const token = (await value.textContent()) ?? '';
  await expect(issued.getByText(`curl -u globex:${token} -fLO`)).toBeVisible();
  await captureScreen(page, 'customer-token', SCREEN_RULES);
  await issued.getByRole('button', { name: 'Done' }).click();

  const row = tokenRow(page, 'globex-ci');
  await expect(row).toContainText('Never used');
  await expect(row).toContainText('customer-releases');
  await expect(page.getByText(token)).toHaveCount(0);
  await page.reload();
  await expect(row).toBeVisible();
  await expect(page.getByText(token)).toHaveCount(0);
  expect(await download(server.url, 'globex', token)).toBe(200);

  await row.getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Revoke' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Revoke Token?' });
  await confirm.getByRole('button', { name: 'Revoke' }).click();
  await expect(toast(page, 'Token globex-ci revoked')).toBeVisible();
  await expect(page.getByText('This customer has no tokens.')).toBeVisible();
  expect(await download(server.url, 'globex', token)).toBe(401);
});

test('disabling stops the tokens, all are revoked and deleting asks for the id', async ({
  page,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server.url, server.adminPassword);
  await ensureRepository(admin);
  await admin.send('POST', '/v1/customers', { id: 'initech', name: 'Initech', reference: '', note: '' });
  const tokens: string[] = [];
  for (const name of ['first', 'second']) {
    const response = await request.post(`${server.url}/service/rest/v1/customers/initech/tokens`, {
      headers: { Authorization: basic('admin', server.adminPassword) },
      data: { name, owner: 'admin', repositories: ['customer-releases'], expiresInDays: 30 },
    });
    expect(response.ok(), await response.text()).toBe(true);
    tokens.push(((await response.json()) as IssuedToken).token);
  }
  const [token = ''] = tokens;
  expect(await download(server.url, 'initech', token)).toBe(200);
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto('/admin/customers/initech');

  const disabled = page.getByRole('switch', { name: /^Disabled/ });
  await disabled.click();
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(toast(page, 'Customer initech saved')).toBeVisible();
  expect(await download(server.url, 'initech', token)).toBe(401);
  await disabled.click();
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect.poll(() => download(server.url, 'initech', token)).toBe(200);

  await page.getByRole('button', { name: 'Revoke All Tokens' }).click();
  const all = page.getByRole('alertdialog', { name: 'Revoke All Tokens?' });
  await expect(all).toContainText('2 tokens of this customer stop working at once. The customer stays.');
  await all.getByRole('button', { name: 'Revoke All Tokens' }).click();
  await expect(toast(page, '2 tokens revoked')).toBeVisible();
  await expect(page.getByText('This customer has no tokens.')).toBeVisible();
  expect(await download(server.url, 'initech', token)).toBe(401);

  await page.getByRole('button', { name: 'Delete Customer' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Delete Customer?' });
  const remove = confirm.getByRole('button', { name: 'Delete', exact: true });
  await expect(remove).toBeDisabled();
  await confirm.getByRole('textbox', { name: 'Customer ID' }).fill('initech');
  await remove.click();
  await expect(toast(page, 'Customer initech deleted')).toBeVisible();
  await expect(page).toHaveURL(/\/admin\/customers$/);
  await expect(page.getByRole('link', { name: 'Initech' })).toHaveCount(0);
});

test('a user without the customers right neither sees nor opens customers', async ({
  page,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server.url, server.adminPassword);
  await admin.createUser('cust-outsider', 'outsider-pass-1', 'astrum:selectors:read');
  await signInAs(page, 'cust-outsider', 'outsider-pass-1');
  await page.getByRole('navigation', { name: 'Main menu' }).getByRole('link', { name: 'Settings' }).click();
  await expect(page.getByRole('link', { name: /^Content Selectors/ })).toBeVisible();
  await expect(page.getByRole('link', { name: /^Customers/ })).toHaveCount(0);
  for (const path of ['/admin/customers', '/admin/customers/globex']) {
    await page.goto(path);
    await expect(page.getByRole('heading', { level: 1, name: 'You cannot open this page' })).toBeVisible();
    await expect(page.getByRole('button', { name: /Create Customer|Issue Token/ })).toHaveCount(0);
  }
});
