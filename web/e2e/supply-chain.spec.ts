import { createHash, generateKeyPairSync, type KeyObject, sign } from 'node:crypto';
import type { APIRequestContext } from '@playwright/test';
import { AdminApi } from './admin-api';
import { adminFetch } from './browse-seed';
import { expect, type Server, test } from './fixtures';
import { captureScreen, SCREEN_RULES } from './rules';
import { signInAs } from './security-support';

const REPOSITORY = 'chain-docker';
const OCI_MANIFEST = 'application/vnd.oci.image.manifest.v1+json';
const OCI_CONFIG = 'application/vnd.oci.image.config.v1+json';
const EMPTY = 'application/vnd.oci.empty.v1+json';
const LAYER = 'application/vnd.oci.image.layer.v1.tar+gzip';
const COSIGN = 'application/vnd.dev.cosign.artifact.sig.v1+json';
const SIMPLE_SIGNING = 'application/vnd.dev.cosign.simplesigning.v1+json';
const IN_TOTO = 'application/vnd.in-toto+json';
const SPDX = 'application/spdx+json';

interface Descriptor {
  mediaType: string;
  digest: string;
  size: number;
  annotations?: Record<string, string>;
}

interface Manifest {
  schemaVersion: 2;
  mediaType: string;
  artifactType?: string;
  config: Descriptor;
  layers: Descriptor[];
  subject?: Descriptor;
}

interface Image {
  name: string;
  manifest: Descriptor;
}

interface Artifact {
  type: string;
  layerType: string;
  payload: Buffer;
  annotations?: Record<string, string>;
}

interface Chain {
  attestation: string;
  sbom: string;
}

let seeded: Promise<Chain> | null = null;

function digestOf(data: Buffer): string {
  return `sha256:${createHash('sha256').update(data).digest('hex')}`;
}

function short(digest: string): string {
  return `${digest.slice(0, 'sha256:'.length + 12)}…`;
}

function registry(server: Server) {
  const call = adminFetch(server.url, server.adminPassword);

  async function blob(image: string, mediaType: string, data: Buffer): Promise<Descriptor> {
    const digest = digestOf(data);
    const response = await call(`/v2/${REPOSITORY}/${image}/blobs/uploads/?digest=${digest}`, {
      method: 'POST',
      headers: { 'content-type': 'application/octet-stream' },
      body: new Uint8Array(data),
    });
    expect(response.status, await response.text()).toBe(201);
    return { mediaType, digest, size: data.length };
  }

  async function manifest(image: string, document: Manifest, tag?: string): Promise<Descriptor> {
    const data = Buffer.from(JSON.stringify(document));
    const digest = digestOf(data);
    const response = await call(`/v2/${REPOSITORY}/${image}/manifests/${tag ?? digest}`, {
      method: 'PUT',
      headers: { 'content-type': document.mediaType },
      body: new Uint8Array(data),
    });
    expect(response.status, await response.text()).toBe(201);
    return { mediaType: document.mediaType, digest, size: data.length };
  }

  return {
    async image(name: string): Promise<Image> {
      const config = await blob(name, OCI_CONFIG, Buffer.from('{"os":"linux","architecture":"amd64"}'));
      const layer = await blob(name, LAYER, Buffer.from(`layer of ${name}`));
      const pushed = await manifest(
        name,
        { schemaVersion: 2, mediaType: OCI_MANIFEST, config, layers: [layer] },
        '1.0',
      );
      return { name, manifest: pushed };
    },

    async attach(subject: Image, artifact: Artifact): Promise<string> {
      const config = await blob(subject.name, EMPTY, Buffer.from('{}'));
      const layer = await blob(subject.name, artifact.layerType, artifact.payload);
      const pushed = await manifest(subject.name, {
        schemaVersion: 2,
        mediaType: OCI_MANIFEST,
        artifactType: artifact.type,
        config,
        layers: [{ ...layer, annotations: artifact.annotations }],
        subject: subject.manifest,
      });
      return pushed.digest;
    },
  };
}

function signature(subject: Image, key: KeyObject): Artifact {
  const payload = Buffer.from(
    JSON.stringify({
      critical: {
        identity: { 'docker-reference': subject.name },
        image: { 'docker-manifest-digest': subject.manifest.digest },
        type: 'cosign container image signature',
      },
      optional: null,
    }),
  );
  return {
    type: COSIGN,
    layerType: SIMPLE_SIGNING,
    payload,
    annotations: { 'dev.cosignproject.cosign/signature': sign(null, payload, key).toString('base64') },
  };
}

function library(name: string, version: string, license: string) {
  return {
    name,
    versionInfo: version,
    licenseConcluded: license,
    externalRefs: [{ referenceType: 'purl', referenceLocator: `pkg:npm/${name}@${version}` }],
  };
}

async function publish(request: APIRequestContext, server: Server): Promise<Chain> {
  const admin = new AdminApi(request, server.url, server.adminPassword);
  const trusted = generateKeyPairSync('ed25519');
  const foreign = generateKeyPairSync('ed25519');
  await admin.send('POST', '/v1/security/keys', {
    name: 'chain-key',
    publicKey: trusted.publicKey.export({ type: 'spki', format: 'pem' }),
  });
  await admin.send('POST', '/v1/security/policies', {
    name: 'chain-signatures',
    signatures: { mode: 'report', keys: ['chain-key'] },
  });
  await admin.createRepository('docker', 'hosted', {
    name: REPOSITORY,
    online: true,
    storage: { blobStoreName: 'default', strictContentTypeValidation: false, writePolicy: 'ALLOW' },
    docker: { v1Enabled: false, forceBasicAuth: true, pathEnabled: true },
    policy: { name: 'chain-signatures' },
  });
  const docker = registry(server);
  const signed = await docker.image('team/signed');
  await docker.attach(signed, signature(signed, trusted.privateKey));
  const attestation = await docker.attach(signed, {
    type: IN_TOTO,
    layerType: IN_TOTO,
    payload: Buffer.from(
      JSON.stringify({
        _type: 'https://in-toto.io/Statement/v1',
        subject: [{ name: signed.name, digest: { sha256: signed.manifest.digest.slice('sha256:'.length) } }],
        predicateType: 'https://slsa.dev/provenance/v1',
        predicate: {},
      }),
    ),
  });
  const sbom = await docker.attach(signed, {
    type: SPDX,
    layerType: SPDX,
    payload: Buffer.from(
      JSON.stringify({
        spdxVersion: 'SPDX-2.3',
        packages: [library('left-pad', '1.3.0', 'MIT'), library('typescript', '5.9.0', 'Apache-2.0')],
      }),
    ),
  });
  const forged = await docker.image('team/forged');
  await docker.attach(forged, signature(forged, foreign.privateKey));
  await docker.image('team/bare');
  return { attestation, sbom };
}

function seed(request: APIRequestContext, server: Server): Promise<Chain> {
  seeded ??= publish(request, server);
  return seeded;
}

function componentPage(image: string): string {
  return `/search/component/${encodeURIComponent(`docker::${image}`)}?version=1.0`;
}

test('the image page shows the signer, the provenance and the SBOM packages', async ({
  page,
  request,
  server,
}) => {
  const chain = await seed(request, server);
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto(componentPage('team/signed'));
  await expect(page.getByRole('heading', { level: 1, name: 'signed v1.0' })).toBeVisible();

  const signatures = page.getByRole('region', { name: 'Signatures' });
  await signatures.scrollIntoViewIfNeeded();
  const line = signatures.getByRole('listitem').filter({ hasText: 'Referrer' });
  await expect(line).toContainText('Verified by chain-key');
  await expect(signatures.getByText('1 attestation')).toBeVisible();
  await expect(signatures.getByText(short(chain.attestation))).toBeVisible();

  const sbom = page.getByRole('region', { name: 'SBOM', exact: true });
  await expect(sbom.getByRole('button', { name: /^SPDX/ })).toHaveAttribute('aria-pressed', 'true');
  await expect(sbom.getByRole('button', { name: /^SPDX/ })).toContainText(short(chain.sbom));
  await expect(sbom.getByText('2 packages')).toBeVisible();
  const packages = sbom.getByRole('table', { name: 'Packages of the SBOM' });
  await expect(packages.getByRole('rowheader')).toHaveText(['left-pad', 'typescript']);
  await expect(packages.getByRole('cell', { name: 'pkg:npm/left-pad@1.3.0' })).toBeVisible();
  await captureScreen(page, 'supply-chain', SCREEN_RULES);

  const filter = sbom.getByRole('textbox', { name: 'Filter packages' });
  await filter.fill('MIT');
  await expect(sbom.getByText('1 package')).toBeVisible();
  await expect(packages.getByRole('rowheader')).toHaveText(['left-pad']);
  await filter.fill('no-such-package');
  await expect(sbom.getByText('No package matches the filter')).toBeVisible();
});

test('an untrusted signature is invalid and a bare image shows nothing attached', async ({
  page,
  request,
  server,
}) => {
  await seed(request, server);
  await signInAs(page, 'admin', server.adminPassword);
  await page.goto(componentPage('team/forged'));
  const signatures = page.getByRole('region', { name: 'Signatures' });
  await signatures.scrollIntoViewIfNeeded();
  await expect(signatures.getByRole('listitem').filter({ hasText: 'Referrer' })).toContainText('Invalid');
  await expect(signatures.getByText(/Verified/)).toHaveCount(0);

  await page.goto(componentPage('team/bare'));
  await signatures.scrollIntoViewIfNeeded();
  await expect(signatures.getByText('No signatures are attached to this image')).toBeVisible();
  await expect(page.getByText('No SBOMs are attached to this image')).toBeVisible();
});

test('a user without the rights sees nothing of the image', async ({ browser, page, request, server }) => {
  await seed(request, server);
  const admin = new AdminApi(request, server.url, server.adminPassword);
  await admin.createUser('chain-searcher', 'searcher-pass-1', 'astrum:search:read');
  await admin.createUser('chain-stranger', 'stranger-pass-1', 'astrum:selectors:read');

  await signInAs(page, 'chain-searcher', 'searcher-pass-1');
  await expect(
    page.getByRole('navigation', { name: 'Main menu' }).getByRole('link', { name: 'Browse' }),
  ).toHaveCount(0);
  await page.goto(componentPage('team/signed'));
  await expect(page.getByRole('heading', { level: 1, name: 'Component not found' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Signatures' })).toHaveCount(0);

  const context = await browser.newContext({ baseURL: server.url });
  try {
    const stranger = await context.newPage();
    await signInAs(stranger, 'chain-stranger', 'stranger-pass-1');
    await stranger.goto(componentPage('team/signed'));
    await expect(
      stranger.getByRole('heading', { level: 1, name: 'You cannot open this page' }),
    ).toBeVisible();
  } finally {
    await context.close();
  }
});
