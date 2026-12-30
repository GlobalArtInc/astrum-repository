import { connect, createServer, type Socket } from 'node:net';
import { networkInterfaces } from 'node:os';
import type { APIRequestContext, Page } from '@playwright/test';
import { AdminApi } from './admin-api';
import { expect, test } from './fixtures';
import { captureScreen, SCREEN_RULES } from './rules';
import { basic, choose, signInAs, toast } from './security-support';
import { startServer } from './server';

const PRIVATE_ADDRESS =
  /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.)/;
const STORAGE = { blobStoreName: 'default', strictContentTypeValidation: false, writePolicy: 'ALLOW' };

interface Relay {
  url: string;
  close(): Promise<void>;
}

interface Peer {
  url: string;
  token: string;
  admin: AdminApi;
  status(path: string): Promise<number>;
  stop(): Promise<void>;
}

interface IssuedToken {
  token: string;
}

function privateAddress(): string {
  const found = Object.values(networkInterfaces())
    .flatMap((entries) => entries ?? [])
    .find((entry) => entry.family === 'IPv4' && !entry.internal && PRIVATE_ADDRESS.test(entry.address));
  if (!found) {
    throw new Error('replication needs a private IPv4 address: the server refuses loopback remotes');
  }
  return found.address;
}

async function relay(target: string): Promise<Relay> {
  const host = privateAddress();
  const upstream = new URL(target);
  const sockets = new Set<Socket>();
  const listener = createServer((incoming) => {
    const outgoing = connect(Number(upstream.port), upstream.hostname);
    sockets.add(incoming);
    incoming.on('close', () => sockets.delete(incoming));
    incoming.on('error', () => outgoing.destroy());
    outgoing.on('error', () => incoming.destroy());
    incoming.pipe(outgoing).pipe(incoming);
  });
  await new Promise<void>((done, fail) => {
    listener.once('error', fail);
    listener.listen(0, host, done);
  });
  const address = listener.address();
  const port = typeof address === 'object' && address ? address.port : 0;
  return {
    url: `http://${host}:${port}`,
    close: async () => {
      for (const socket of sockets) {
        socket.destroy();
      }
      await new Promise((done) => listener.close(done));
    },
  };
}

async function startPeer(request: APIRequestContext, repository: string): Promise<Peer> {
  const running = await startServer({ port: 0 });
  const forward = await relay(running.url);
  const headers = { Authorization: basic('admin', running.adminPassword) };
  const admin = new AdminApi(request, running.url, running.adminPassword);
  await admin.createRepository('raw', 'hosted', { name: repository, online: true, storage: STORAGE });
  const issued = await request.post(`${running.url}/service/rest/internal/access-tokens`, {
    headers,
    data: { name: 'replication', scope: 'WRITE', expiresInDays: null },
  });
  expect(issued.status(), await issued.text()).toBe(201);
  const { token } = (await issued.json()) as IssuedToken;
  return {
    url: forward.url,
    token,
    admin,
    status: async (path) => (await request.get(`${running.url}${path}`, { headers })).status(),
    stop: async () => {
      await forward.close();
      await running.stop();
    },
  };
}

function remoteRow(page: Page, name: string) {
  return page
    .getByRole('table', { name: 'Replication remotes' })
    .getByRole('row')
    .filter({ has: page.getByRole('rowheader', { name, exact: true }) });
}

test('a remote is validated, saved, checked, edited and deleted', async ({ page, request, server }) => {
  test.setTimeout(120_000);
  const peer = await startPeer(request, 'check-target');
  try {
    await signInAs(page, 'admin', server.adminPassword);
    await page.getByRole('navigation', { name: 'Main menu' }).getByRole('link', { name: 'Settings' }).click();
    await page.getByRole('link', { name: /^Replication/ }).click();
    await expect(page).toHaveURL(/\/admin\/replication$/);
    await expect(page.getByRole('heading', { level: 1, name: 'Replication' })).toBeVisible();

    await page.getByRole('button', { name: 'Add remote' }).click();
    const created = page.getByRole('dialog', { name: 'New remote' });
    await created.getByRole('textbox', { name: 'Name', exact: true }).fill('peer-check');
    await created.getByRole('textbox', { name: 'URL' }).fill(peer.url);
    await created.getByLabel(/^Token/).fill(peer.token);
    await created.getByRole('button', { name: 'Save' }).click();
    await expect(
      created.getByText('Use https, or http only when private network addresses are allowed'),
    ).toBeVisible();
    await created.getByRole('switch', { name: /^Allow private network addresses/ }).click();
    await expect(created.getByText(/loopback and link-local stay refused/)).toBeVisible();
    await created.getByRole('button', { name: 'Save' }).click();
    await expect(toast(page, 'Remote peer-check saved')).toBeVisible();
    await expect(created).toHaveCount(0);

    const row = remoteRow(page, 'peer-check');
    await expect(row.getByText('Never')).toBeVisible();
    await row.getByRole('button', { name: 'Check connection' }).click();
    const report = page.getByRole('status').filter({ hasText: /peer-check answered: protocol \d+, Astrum / });
    await expect(report).toContainText(/Formats: .*raw/);
    await expect(row.getByText('Never')).toHaveCount(0);
    await captureScreen(page, 'replication-remotes', SCREEN_RULES);

    await row.getByRole('button', { name: 'Edit remote peer-check' }).click();
    const edited = page.getByRole('dialog', { name: 'Edit remote' });
    await expect(edited.getByText('Token is set, leave empty to keep it')).toBeVisible();
    await edited.getByRole('textbox', { name: 'URL' }).fill('http://10.255.255.1:8443');
    await expect(edited.getByText('The URL changed, so the token must be entered again')).toBeVisible();
    await edited.getByRole('button', { name: 'Save' }).click();
    await expect(
      edited.getByText('Enter the token: the URL is new or the token is not stored'),
    ).toBeVisible();
    await edited.getByRole('button', { name: 'Cancel' }).click();
    await expect(row).toContainText(peer.url);

    await row.getByRole('button', { name: 'Delete remote peer-check' }).click();
    const confirm = page.getByRole('alertdialog', { name: 'Delete remote peer-check?' });
    await confirm.getByRole('button', { name: 'Delete' }).click();
    await expect(toast(page, 'Remote peer-check deleted')).toBeVisible();
    await expect(row).toHaveCount(0);
  } finally {
    await peer.stop();
  }
});

test('a replication sends components, shows its state, pauses and is deleted', async ({
  page,
  request,
  server,
}) => {
  test.setTimeout(180_000);
  const peer = await startPeer(request, 'copy-target');
  try {
    const admin = new AdminApi(request, server.url, server.adminPassword);
    await admin.createRepository('raw', 'hosted', { name: 'copy-source', online: true, storage: STORAGE });
    await admin.send('POST', '/v1/replication/remotes', {
      name: 'peer-copy',
      url: peer.url,
      token: peer.token,
      allowPrivateNetwork: true,
    });
    await signInAs(page, 'admin', server.adminPassword);
    await page.goto('/admin/replication');
    await page.getByRole('tab', { name: 'Replications' }).click();
    await page.getByRole('button', { name: 'Add replication' }).click();
    const dialog = page.getByRole('dialog', { name: 'New replication' });
    await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('nightly');
    await choose(page, 'Source repository', 'copy-source');
    await choose(page, /^Remote$/, 'peer-copy');
    await dialog.getByRole('textbox', { name: 'Remote repository' }).fill('copy-target');
    await dialog.getByRole('spinbutton', { name: /^Settle time/ }).fill('0');
    await dialog.getByRole('button', { name: 'Save' }).click();
    await expect(toast(page, 'Replication nightly saved')).toBeVisible();
    await expect(dialog).toHaveCount(0);

    await admin.upload('copy-source', 'docs/first.txt', 'first');
    await expect
      .poll(() => peer.status('/repository/copy-target/docs/first.txt'), { timeout: 90_000 })
      .toBe(200);

    const row = page
      .getByRole('table', { name: 'Replications' })
      .getByRole('row')
      .filter({ has: page.getByRole('rowheader', { name: 'nightly', exact: true }) });
    await expect(async () => {
      await page.getByRole('main').getByRole('button', { name: 'Refresh' }).click();
      await expect(row.getByRole('time')).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 60_000 });
    await expect(row.getByRole('cell', { name: 'OK', exact: true })).toBeVisible();
    await expect(row.getByRole('cell', { name: 'up to date' })).toBeVisible();
    await expect(row).toContainText('peer-copy · copy-target');
    await expect(row).toContainText('All components');
    await captureScreen(page, 'replication-replications', SCREEN_RULES);

    await row.getByRole('link', { name: 'nightly' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'nightly' })).toBeVisible();
    await expect(page.getByText('Last reconcile')).toBeVisible();
    await expect(page.getByText('No items in this state')).toBeVisible();
    await page.getByRole('button', { name: 'Reconcile now' }).click();
    await expect(toast(page, 'Reconcile started')).toBeVisible();
    await captureScreen(page, 'replication-detail', SCREEN_RULES);

    await page.goto('/admin/replication?tab=replications');
    await row.getByRole('switch', { name: 'Disable replication nightly' }).click();
    await expect(toast(page, 'Replication nightly disabled')).toBeVisible();
    await expect(row.getByRole('cell', { name: 'Disabled', exact: true })).toBeVisible();
    await page.reload();
    await expect(row.getByRole('switch', { name: 'Enable replication nightly' })).not.toBeChecked();
    await admin.upload('copy-source', 'docs/paused.txt', 'paused');
    await page.waitForTimeout(20_000);
    expect(await peer.status('/repository/copy-target/docs/paused.txt')).toBe(404);
    await row.getByRole('switch', { name: 'Enable replication nightly' }).click();
    await expect(toast(page, 'Replication nightly enabled')).toBeVisible();
    await expect(row.getByRole('switch', { name: 'Disable replication nightly' })).toBeChecked();

    await page.getByRole('tab', { name: 'Remotes' }).click();
    await remoteRow(page, 'peer-copy').getByRole('button', { name: 'Delete remote peer-copy' }).click();
    const refused = page.getByRole('alertdialog', { name: 'Delete remote peer-copy?' });
    await refused.getByRole('button', { name: 'Delete' }).click();
    await expect(refused.getByRole('alert')).toContainText('nightly');
    await refused.getByRole('button', { name: 'Cancel' }).click();

    await page.getByRole('tab', { name: 'Replications' }).click();
    await row.getByRole('button', { name: 'Delete replication nightly' }).click();
    const confirm = page.getByRole('alertdialog', { name: 'Delete replication nightly?' });
    await expect(confirm).toContainText('Components already sent stay on the remote.');
    await confirm.getByRole('button', { name: 'Delete' }).click();
    await expect(toast(page, 'Replication nightly deleted')).toBeVisible();
    await expect(page.getByText('No replications yet')).toBeVisible();
    expect(await peer.status('/repository/copy-target/docs/first.txt')).toBe(200);
  } finally {
    await peer.stop();
  }
});

test('a user without the replication right neither sees nor opens replication', async ({
  page,
  request,
  server,
}) => {
  const admin = new AdminApi(request, server.url, server.adminPassword);
  await admin.createUser('repl-outsider', 'outsider-pass-1', 'astrum:selectors:read');
  await signInAs(page, 'repl-outsider', 'outsider-pass-1');
  await page.getByRole('navigation', { name: 'Main menu' }).getByRole('link', { name: 'Settings' }).click();
  await expect(page.getByRole('link', { name: /^Content Selectors/ })).toBeVisible();
  await expect(page.getByRole('link', { name: /^Replication/ })).toHaveCount(0);
  for (const path of ['/admin/replication', '/admin/replication/replications/unknown']) {
    await page.goto(path);
    await expect(page.getByRole('heading', { level: 1, name: 'You cannot open this page' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Add remote' })).toHaveCount(0);
  }
});
