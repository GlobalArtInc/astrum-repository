import { createHash, randomBytes } from 'node:crypto';
import type { APIRequestContext, Page } from '@playwright/test';
import { expect, signIn, test } from './fixtures';
import { shootWhenAsked } from './rules';
import { signInAs } from './security-support';

const CALLBACK = 'http://127.0.0.1:53682/callback';

interface Registration {
  client_id: string;
}

interface Tokens {
  scope: string;
}

interface Connection {
  clientId: string;
  verifier: string;
  path: string;
}

async function connect(request: APIRequestContext, url: string, state: string): Promise<Connection> {
  const registered = await request.post(`${url}/oauth/register`, {
    data: { client_name: 'E2E Agent', redirect_uris: [CALLBACK] },
  });
  expect(registered.status(), await registered.text()).toBe(201);
  const clientId = ((await registered.json()) as Registration).client_id;
  const verifier = randomBytes(32).toString('base64url');
  const query = new URLSearchParams({
    response_type: 'code',
    client_id: clientId,
    redirect_uri: CALLBACK,
    code_challenge: createHash('sha256').update(verifier).digest('base64url'),
    code_challenge_method: 'S256',
    scope: 'read write',
    state,
  });
  return { clientId, verifier, path: `/oauth/authorize?${query}` };
}

async function agentPage(page: Page): Promise<void> {
  await page.route(`${CALLBACK}**`, (route) =>
    route.fulfill({ status: 200, contentType: 'text/html', body: '<h1>Agent</h1>' }),
  );
}

async function returned(page: Page): Promise<URLSearchParams> {
  await expect(page.getByRole('heading', { name: 'Agent', exact: true })).toBeVisible();
  const url = new URL(page.url());
  expect(`${url.origin}${url.pathname}`).toBe(CALLBACK);
  return url.searchParams;
}

async function granted(
  request: APIRequestContext,
  url: string,
  connection: Connection,
  code: string,
): Promise<string> {
  const response = await request.post(`${url}/oauth/token`, {
    form: {
      grant_type: 'authorization_code',
      client_id: connection.clientId,
      redirect_uri: CALLBACK,
      code_verifier: connection.verifier,
      code,
    },
  });
  expect(response.status(), await response.text()).toBe(200);
  return ((await response.json()) as Tokens).scope;
}

test('a visitor signs in, returns to the request and refuses it', async ({ page, request, server }) => {
  const connection = await connect(request, server.url, 'refused-state');
  await agentPage(page);
  await page.goto(connection.path);
  await expect(page).toHaveURL(/\/login\?returnTo=/);
  await signIn(page, server.adminPassword);
  await expect(page).toHaveURL(/\/user\/authorize\?request=/);
  await expect(
    page.getByRole('heading', { level: 1, name: 'Connect E2E Agent to Astrum Repository?' }),
  ).toBeVisible();
  await expect(page.getByText(/E2E Agent wants to work with Astrum Repository as admin\./)).toContainText(
    'your browser goes back to 127.0.0.1.',
  );
  await expect(page.getByText(/^It can look around/)).toBeVisible();
  await expect(page.getByRole('checkbox', { name: /Allow changes as well/ })).not.toBeChecked();
  await shootWhenAsked(page, 'authorize', page.getByRole('button', { name: 'Deny' }));
  await page.getByRole('button', { name: 'Deny' }).click();
  const answer = await returned(page);
  expect(answer.get('error')).toBe('access_denied');
  expect(answer.get('state')).toBe('refused-state');
  expect(answer.get('code')).toBeNull();
});

test('consent grants reading only unless changes are allowed', async ({ page, request, server }) => {
  await signInAs(page, 'admin', server.adminPassword);
  await agentPage(page);
  for (const write of [false, true]) {
    const state = write ? 'write-state' : 'read-state';
    const connection = await connect(request, server.url, state);
    await page.goto(connection.path);
    const changes = page.getByRole('checkbox', { name: /Allow changes as well/ });
    await expect(changes).not.toBeChecked();
    if (write) {
      await changes.click();
      await expect(changes).toBeChecked();
    }
    await page.getByRole('button', { name: 'Allow', exact: true }).click();
    const answer = await returned(page);
    expect(answer.get('state')).toBe(state);
    const code = answer.get('code') ?? '';
    expect(code).not.toBe('');
    expect(await granted(request, server.url, connection, code)).toBe(write ? 'read write' : 'read');
  }
});
