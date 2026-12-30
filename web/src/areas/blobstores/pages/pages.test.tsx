import { configure, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { UiState } from '../../../api';
import { ADMIN_STATE, fakeServer, jsonResponse, renderWithApp } from '../../../test/render';
import type { UiBlobStore } from '../types';
import BlobStorePage from './BlobStorePage';
import BlobStoresPage from './BlobStoresPage';
import CreateBlobStorePage from './CreateBlobStorePage';

vi.setConfig({ testTimeout: 30_000 });
configure({ asyncUtilTimeout: 5_000 });

const LIST = '/service/rest/internal/ui/blobstores';

function store(name: string, extra: Partial<UiBlobStore> = {}): UiBlobStore {
  return {
    name,
    type: 'File',
    path: name,
    unavailable: false,
    blobCount: 0,
    totalSize: 0,
    availableSpace: 10 * 1024 * 1024 * 1024,
    softQuota: null,
    quotaStatus: null,
    forecast: null,
    repositories: [],
    repositoryCount: 0,
    groups: [],
    deletable: true,
    ...extra,
  };
}

const STORES: UiBlobStore[] = [
  store('default', {
    blobCount: 12,
    totalSize: 4096,
    repositories: ['raw-files'],
    repositoryCount: 1,
    deletable: false,
  }),
  store('one', { groups: ['pool'], deletable: false, blobCount: 3 }),
  store('two', { groups: ['pool'], deletable: false }),
  store('spare'),
  store('pool', {
    type: 'Group',
    members: ['one', 'two'],
    fillPolicy: 'writeToFirst',
    softQuota: { type: 'spaceUsedQuota', limit: 1024 },
    quotaStatus: { violation: true, message: 'Blob store pool uses 3 KB of its 1 KB limit' },
  }),
];

afterEach(() => {
  vi.unstubAllGlobals();
});

function serve(handlers: Parameters<typeof fakeServer>[0]) {
  const server = fakeServer({ [`GET ${LIST}`]: () => jsonResponse(STORES), ...handlers });
  vi.stubGlobal('fetch', server.fetch);
  return server;
}

function page(path: string, state: UiState = ADMIN_STATE) {
  return renderWithApp(null, {
    state,
    path,
    routes: [
      { path: '/admin/repository/blobstores', element: <BlobStoresPage /> },
      { path: '/admin/repository/blobstores/create/:type', element: <CreateBlobStorePage /> },
      { path: '/admin/repository/blobstores/:type/:name', element: <BlobStorePage /> },
    ],
  });
}

describe('the blob store list', () => {
  it('shows the old columns and opens a store from its row', async () => {
    serve({
      'GET /service/rest/v1/blobstores/group/pool': () =>
        jsonResponse({ name: 'pool', softQuota: null, members: ['one'], fillPolicy: 'writeToFirst' }),
    });
    page('/admin/repository/blobstores');
    const pool = await screen.findByRole('row', { name: 'Open pool' });
    expect(within(pool).getByText('Group')).toBeInTheDocument();
    const def = screen.getByRole('row', { name: 'Open default' });
    expect(within(def).getByText('Started')).toBeInTheDocument();
    expect(within(def).getByText('File')).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'What is a blob store?' })).toBeInTheDocument();
    await userEvent.type(screen.getByRole('searchbox', { name: 'Filter by name...' }), 'spa');
    expect(screen.queryByRole('row', { name: 'Open pool' })).not.toBeInTheDocument();
    await userEvent.clear(screen.getByRole('searchbox', { name: 'Filter by name...' }));
    await userEvent.click(screen.getByRole('row', { name: 'Open pool' }));
    expect(await screen.findByRole('heading', { name: 'Edit: pool' })).toBeInTheDocument();
  });
});

describe('the fill forecast', () => {
  const filling = store('filling', {
    forecast: { daysUntilFull: 11.2, bytesPerDay: 1000, basis: 'capacity', sampleDays: 9 },
  });
  const quiet = store('quiet', {
    forecast: { daysUntilFull: null, bytesPerDay: 0, basis: 'capacity', sampleDays: 9 },
  });

  it('shows the days left in the list only for a store that has a value', async () => {
    serve({ [`GET ${LIST}`]: () => jsonResponse([filling, quiet]) });
    page('/admin/repository/blobstores');
    const row = await screen.findByRole('row', { name: 'Open filling' });
    expect(within(row).getByText('Full in 12 days')).toBeInTheDocument();
    expect(
      within(screen.getByRole('row', { name: 'Open quiet' })).queryByText(/Full in/),
    ).not.toBeInTheDocument();
  });

  it('explains the forecast on the page of the store', async () => {
    serve({
      [`GET ${LIST}`]: () => jsonResponse([filling]),
      'GET /service/rest/v1/blobstores/file/filling': () =>
        jsonResponse({ softQuota: null, path: 'filling' }),
    });
    page('/admin/repository/blobstores/file/filling');
    expect(
      await screen.findByText('At the growth of the last 9 days this blob store will be full in 12 days.'),
    ).toBeInTheDocument();
  });
});

describe('a blob store page', () => {
  it('refuses to delete a used store', async () => {
    serve({
      'GET /service/rest/v1/blobstores/file/default': () =>
        jsonResponse({ softQuota: null, path: 'default' }),
    });
    page('/admin/repository/blobstores/file/default');
    expect(await screen.findByRole('button', { name: 'Delete' })).toBeDisabled();
    expect(screen.getByText('File Blob Store')).toBeInTheDocument();
    expect(await screen.findByRole('textbox', { name: /Path/ })).toHaveValue('default');
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  });

  it('shows what a store holds and that tiering moved it when no repository uses it', async () => {
    serve({
      'GET /service/rest/v1/blobstores/file/spare': () => jsonResponse({ softQuota: null, path: 'spare' }),
      'GET /service/rest/internal/ui/blobstores/spare/usage': () => jsonResponse({ assets: 3, bytes: 4096 }),
    });
    page('/admin/repository/blobstores/file/spare');
    expect(await screen.findByText('Assets')).toBeInTheDocument();
    expect(screen.getByText('3')).toBeInTheDocument();
    expect(screen.getByTitle(/4,096/)).toBeInTheDocument();
    expect(screen.getByText('Assets were moved here by a tiering task.')).toBeInTheDocument();
  });

  it('shows the figures without the note for a store that a repository uses', async () => {
    serve({
      'GET /service/rest/v1/blobstores/file/default': () =>
        jsonResponse({ softQuota: null, path: 'default' }),
      'GET /service/rest/internal/ui/blobstores/default/usage': () =>
        jsonResponse({ assets: 12, bytes: 4096 }),
    });
    page('/admin/repository/blobstores/file/default');
    expect(await screen.findByText('12')).toBeInTheDocument();
    expect(screen.queryByText('Assets were moved here by a tiering task.')).not.toBeInTheDocument();
  });

  it('shows the refusal of a member removal on the members field', async () => {
    const server = serve({
      'GET /service/rest/v1/blobstores/group/pool': () =>
        jsonResponse({
          name: 'pool',
          softQuota: { type: 'spaceUsedQuota', limit: 1024 },
          members: ['one', 'two'],
          fillPolicy: 'writeToFirst',
        }),
      'PUT /service/rest/v1/blobstores/group/pool': () =>
        jsonResponse(
          [{ id: 'members', message: 'one holds 3 blobs of the group; removing it would lose them' }],
          400,
        ),
    });
    page('/admin/repository/blobstores/group/pool');
    const members = await screen.findByRole('list', { name: 'Member stores' });
    const first = within(members).getAllByRole('listitem')[0] as HTMLElement;
    await userEvent.click(within(first).getByRole('button', { name: 'Remove' }));
    await userEvent.click(screen.getByRole('combobox', { name: /Member stores/ }));
    expect(screen.getAllByRole('option').map((option) => option.textContent)).toEqual([
      'one (File)',
      'spare (File)',
    ]);
    await userEvent.click(screen.getByRole('option', { name: 'spare (File)' }));
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(
      await screen.findByText('one holds 3 blobs of the group; removing it would lose them'),
    ).toBeInTheDocument();
    const put = server.calls.find((call) => call.method === 'PUT');
    expect(put?.body).toEqual({
      name: 'pool',
      softQuota: { type: 'spaceUsedQuota', limit: 1024 },
      members: ['two', 'spare'],
      fillPolicy: 'writeToFirst',
    });
  });

  it('turns a store into a group under a new name', async () => {
    const server = serve({
      'GET /service/rest/v1/blobstores/file/spare': () => jsonResponse({ softQuota: null, path: 'spare' }),
      'POST /service/rest/v1/blobstores/group/convert/spare/spare-disk': () =>
        new Response(null, { status: 204 }),
    });
    page('/admin/repository/blobstores/file/spare');
    await userEvent.click(await screen.findByRole('button', { name: 'Convert to Group' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Convert spare to a group?' });
    const member = within(dialog).getByRole('textbox', { name: /New name of the current store/ });
    expect(member).toHaveValue('spare-original');
    await userEvent.clear(member);
    await userEvent.type(member, '_bad');
    expect(within(dialog).getByRole('button', { name: 'Convert' })).toBeDisabled();
    await userEvent.clear(member);
    await userEvent.type(member, 'spare-disk');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Convert' }));
    expect(await screen.findByText('Blob store "spare" is now a group')).toBeInTheDocument();
    expect(server.calls.some((call) => call.method === 'POST')).toBe(true);
  });

  it('offers no conversion for groups and their members', async () => {
    serve({
      'GET /service/rest/v1/blobstores/file/one': () => jsonResponse({ softQuota: null, path: 'one' }),
    });
    page('/admin/repository/blobstores/file/one');
    expect(await screen.findByRole('textbox', { name: /Path/ })).toHaveValue('one');
    expect(screen.queryByRole('button', { name: 'Convert to Group' })).not.toBeInTheDocument();
  });

  it('is read only without the update permission', async () => {
    serve({
      'GET /service/rest/v1/blobstores/file/spare': () => jsonResponse({ softQuota: null, path: 'spare' }),
    });
    page('/admin/repository/blobstores/file/spare', {
      ...ADMIN_STATE,
      permissions: ['astrum:blobstores:read'],
    });
    expect(await screen.findByText('You can read these settings but not change them.')).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: /Path/ })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Save' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Delete' })).not.toBeInTheDocument();
  });
});

describe('creating a blob store', () => {
  it('asks a remote store for its agent and token', async () => {
    const server = serve({
      'POST /service/rest/v1/blobstores/remote': () => new Response(null, { status: 201 }),
    });
    page('/admin/repository/blobstores/create/remote');
    const next = await screen.findByRole('button', { name: 'Continue' });
    await userEvent.type(await screen.findByRole('textbox', { name: /Name/ }), 'far');
    await userEvent.type(screen.getByRole('textbox', { name: /Agent address/ }), 'https://storage1:8090');
    await userEvent.click(next);
    await userEvent.type(await screen.findByLabelText(/Agent token/), 't'.repeat(40));
    await userEvent.click(screen.getByRole('button', { name: 'Continue' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Create Blob Store' }));
    await waitFor(() => expect(server.calls.some((call) => call.method === 'POST')).toBe(true));
    expect(server.calls.find((call) => call.method === 'POST')?.body).toEqual({
      name: 'far',
      url: 'https://storage1:8090',
      token: 't'.repeat(40),
      certificate: null,
      softQuota: null,
    });
  });

  it('walks through the basic, credential and advanced steps', async () => {
    const server = serve({
      'POST /service/rest/v1/blobstores/file': () => new Response(null, { status: 204 }),
    });
    page('/admin/repository/blobstores/create/file');
    const next = await screen.findByRole('button', { name: 'Continue' });
    expect(next).toBeDisabled();
    await userEvent.type(await screen.findByRole('textbox', { name: /Name/ }), 'archive');
    await userEvent.type(screen.getByRole('textbox', { name: /Path/ }), 'archive');
    await userEvent.click(next);
    expect(await screen.findByText('No Credentials Needed')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Continue' }));
    await userEvent.click(await screen.findByRole('checkbox', { name: 'Enable Soft Quota' }));
    await userEvent.type(screen.getByRole('spinbutton', { name: /Constraint Limit/ }), '2');
    await userEvent.click(screen.getByRole('button', { name: 'Create Blob Store' }));
    await waitFor(() => expect(server.calls.some((call) => call.method === 'POST')).toBe(true));
    expect(server.calls.find((call) => call.method === 'POST')?.body).toEqual({
      name: 'archive',
      path: 'archive',
      softQuota: { type: 'spaceUsedQuota', limit: 2 * 1024 * 1024 },
    });
    expect(await screen.findByText('Blob store "archive" created')).toBeInTheDocument();
  });
});
