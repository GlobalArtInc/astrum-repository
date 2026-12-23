# Astrum Repository: project memory

Astrum Repository is GlobalArt's artifact repository manager, running in production at
https://astrum.globalart.hu. It is a Rust server (Cargo workspace in `crates/`) with a React web UI in
`web/`, written from scratch to replace the earlier Java server, a modified upstream repository manager
with the Astrum One UI. M6 removed that server and its attribution; its code is in the git history before the commit
"Remove the Java server and its build" (find it with `git log --diff-filter=D --oneline -- pom.xml`). The
decisions, the clean-room rules, the milestones and the history of the rewrite were kept in `.claude/rewrite/`,
removed on 2026-10-20 (find it with `git log --diff-filter=D --oneline -- .claude/rewrite/README.md`). This
repository is public: never commit secrets.

## State
- The server is version `3.2.0` in `Cargo.toml` (tag `v3.2.0`, 2026-12-17); the first release of the Rust line was
  3.0.1 (tag `v3.0.1`, 2026-10-22;
  the Java line was 2.x, its tags `v3.96.4-*` are older and unrelated). It serves the 23 formats
  of the Java server: alpine, apt, cargo, cocoapods, composer, conan, conda, docker (with OCI Distribution 1.1),
  gitlfs, go, helm, huggingface, maven2, npm, nuget, p2, pypi, r, raw, rubygems, swift, terraform and yum, and
  two new ones, pub and Ansible Galaxy (`ansible`); since 2026-10-21 also Open VSX (`openvsx`), pacman,
  Vagrant, Nix (binary cache), Hex, Puppet Forge (`puppet`) and Chef Supermarket (`chef`), built in parallel
  from one brief, one worktree each, a Bazel module registry (`bazel`, `crates/astrum-format-bazel`: hosted, proxy
  of bcr.bazel.build and group, where a module name a hosted member knows is never asked of the proxies), and
  hosted-only remote caches for Turborepo (`turbo`, `crates/astrum-format-turbo`) and Nx (`nx`,
  `crates/astrum-format-nx`); since 2026-10-22 also plugin repositories for IntelliJ Platform IDEs
  (`jetbrains`, `crates/astrum-format-jetbrains`; hosted, proxy and group: hosted ones generate `updatePlugins.xml`, take
  `POST api/updates/upload` and PUT, and all three answer the `idea.plugins.host` requests `plugins/list`, `pluginManager`
  and `plugin/download`, so a proxy of https://plugins.jetbrains.com can replace Marketplace in a closed network).
  Also a JSR registry for Deno and TypeScript packages (`jsr`, `crates/astrum-format-jsr`; hosted, proxy of https://jsr.io and
  group): it serves `@scope/name/meta.json`, `<version>_meta.json` and the files of a version, and takes `deno publish --token`
  at `api/scopes/{scope}/packages/{name}/versions/{version}` (a gzipped tar, read with caps on its size, entries and paths;
  a published version is never replaced); publishing needs a repository domain with `ROOT` routing, because Deno calls `/api/`
  at the root of `JSR_URL`.
  Also a Homebrew proxy (`homebrew`, `crates/astrum-format-homebrew`; proxy only, because brew verifies the signature of the
  index): it passes `api/<name>.jws.json` and `api/internal/<name>.jws.json` from the remote URL (default
  https://formulae.brew.sh/api) and the `homebrew/core` manifests and blobs at `v2/homebrew/core/<image>/...` from the fixed
  origin https://ghcr.io with the anonymous pull token, checking the SHA-256 of a blob against its path before storing it;
  every other path is 404 and never reaches an upstream. brew is pointed at it with `HOMEBREW_API_DOMAIN` and
  `HOMEBREW_ARTIFACT_DOMAIN`, and sends no credentials for the index, so the repository must be readable anonymously.
  Also OPAM (`opam`, `crates/astrum-format-opam`; hosted and proxy, no group because opam ranks repositories itself): a hosted
  repository takes `curl -T` at `packages/<n>/<n>.<v>/opam`, `packages/<n>/<n>.<v>/files/<path>` and
  `cache/<sha256|sha512>/<xx>/<digest>` (the body must match its digest) and generates `repo` and `index.tar.gz`, which is
  rebuilt after every write or delete of a `packages/` file under an advisory lock per repository (at most 50 000 entries);
  a proxy of https://opam.ocaml.org passes `index.tar.gz`, `repo` and the digest-checked `cache/` files and answers 404
  without asking the remote for anything else. Credentials in the URL are unverified with a real opam client.
  Also a hosted-only Buf Schema Registry for Protobuf modules (`protobuf`, `crates/astrum-format-protobuf`: Connect
  services `buf.registry.module.v1` and `buf.registry.owner.v1.OwnerService`, checked with buf 1.75.0; it needs a
  repository domain with `ROOT` routing because buf sends no path prefix, and has no proxy, group or `v1beta1`
  federation yet). Since 2026-10-24 also Chromium extensions (`chrome`, `crates/astrum-format-chrome`: hosted,
  proxy of the update service of the Chrome Web Store, https://clients2.google.com/service/update2/crx, and group;
  all three answer the update protocol at `updates.xml` and at the repository root, packages are CRX3 files at
  `<id>/<version>/<id>-<version>.crx`, and browsers are pointed at a repository by the `ExtensionSettings` policy).
  Also Firefox add-ons (`firefox`, `crates/astrum-format-firefox`; hosted, proxy of
  https://addons.mozilla.org through its API v5, and group): `.xpi` files are kept as `<id>/<version>/<name>-<version>.xpi`,
  installed through the `ExtensionSettings` policy from `<id>/latest.xpi`, and updated through `<id>/updates.json`
  (the add-on's `update_url`) or `update/VersionCheck.php?id=` (the `extensions.update.url` preference); the server
  records whether a file is signed but never signs. Both browser formats were checked on 2026-10-24 with real browsers
  through their managed policies on Linux (Google Chrome in `selenium/standalone-chrome` with
  `/etc/opt/chrome/policies/managed/`, Firefox 158 Release in `selenium/standalone-firefox` with
  `/etc/firefox/policies/policies.json`): Chrome installed a Web Store extension through the proxy and a CRX packed with
  `chrome --pack-extension` through hosted, Firefox installed AMO-signed add-ons through the proxy (by slug) and hosted,
  all through a group. On an unmanaged Mac (or Windows) Chrome marks an off-store `update_url` `[BLOCKED]`, so such a
  check needs Linux or a managed machine. The web interface speaks twelve languages, pulled from Ownlate at build.
- Configuration comes from flags, `ASTRUM_*` environment variables and `<data>/etc/astrum.toml`; PostgreSQL
  is the only database; the image runs as uid 200 on port 8081 with its data in `/astrum-data`. The user
  documentation is in `docs/`.
- Blob stores are file, S3, remote and group (`crates/astrum-blob`). A remote store keeps blobs on another
  server through `astrum-blob-agent` (`crates/astrum-blob-agent`, a second binary in the same image; HTTP
  under `/v1`, bearer token); a group grows a store onto it, with the fill policy `mostFreeSpace`, and
  `POST /service/rest/v1/blobstores/group/convert/{name}/{newNameForOriginal}` turns a store that
  repositories use into a group. No production store uses an agent yet (`docs/configure/blob-stores.md`).
- MCP for agents at `POST /mcp` (`crates/astrum-mcp` is the JSON-RPC protocol, `crates/astrum-api/src/routes/mcp`
  the tools; `docs/use/mcp.md`): stateless Streamable HTTP, access tokens as bearer, the tools call the REST
  routes in process (`crate::loopback`) with the caller already resolved, so rights, validation and audit are
  those of REST. OAuth 2.1 for agents (`crates/astrum-security/src/oauth.rs`, `crates/astrum-api/src/routes/oauth.rs`,
  consent page `web/src/areas/user/AuthorizePage.tsx`): dynamic registration, PKCE S256, tokens `astrum_at_`/`astrum_rt_`
  accepted only on `/mcp`; rate limits in `crates/astrum-api/src/limits.rs`; MCP changes carry `via: mcp` in audit.
  Packages do not travel through the agent's context: `request_upload` stores a one-time ticket (table
  `mcp_upload_ticket`, only the hash of the secret, five minutes) and returns `PUT /mcp/upload/<ticket>`, which
  the agent calls with `curl -T`; the body goes through the code of the REST component upload
  (`crates/astrum-api/src/routes/mcp/upload.rs`); `upload_component` is the base64 variant for files up to 64 KiB.
- Monitoring capabilities (`crates/astrum-api/src/routes/capabilities.rs`, `docs/operate/monitoring.md`):
  `metrics.prometheus` serves `GET /service/metrics/prometheus` (`crates/astrum-api/src/metrics.rs`, a
  hand-written text exposition; request counters come from a layer in `on_domains`, the rest is measured
  per scrape) to callers with `as-metrics-all`, 404 while off; `blobstores.space` (`crates/astrum-api/src/space.rs`)
  checks free space, soft quotas and reachability on one node at a time (advisory lock `astrspac`), keeps
  what it reported in the setting `monitoring.blobStoreSpace.state` and queues messages in
  `notification_delivery` for the channels it names (texts in `crates/astrum-notify/src/alerts.rs`).
- A repository can answer on a domain of its own (`domain` section: `ROOT` whole domain, `PATH` a path on a
  shared domain; `crates/astrum-api/src/domains.rs`, `docs/configure/reverse-proxy.md`). No production
  repository uses one yet: the owner wants `docker-onprem` on `docker-prem.globalart.hu` later, and gitops
  (a route for the host) and DNS are not set up for it.
- Production since 2026-10-18 06:02 UTC: gitops `clusters/prod1/platform/astrum/httproute.yaml` sends
  https://astrum.globalart.hu to the service `astrum-next:8082`, which is `astrum-next.service` on
  `prod1-astrum1` (rootless podman of the user `podman`, port 8082, data `/opt/astrum-next/data`, database
  `astrum-next` on `prod1-dbms1`); the infra role still names the Rust server `astrum-next`. The test host
  next.astrum.globalart.hu is gone (gitops c186d87).
- Demo stand since 2026-12-03: https://demo.astrum.globalart.hu is `astrum-demo` on `prod1-astrum1` (port 8084, data
  `/opt/astrum-demo`, its own database `astrum-demo`, gitops `demo.yaml`), started with `demo = true` in `astrum.toml`
  (`crates/astrum-api/src/demo.rs`, `docs/configure/runtime.md`): every request that is not GET, HEAD or OPTIONS answers
  403, and anonymous visitors hold only the role `demo-viewer`, built by `tools/demo-data/seed.py` from an allow-list of
  read privileges. The seed runs once from the infra role (pinned by URL and sha256 in `group_vars/astrum/static.yml`,
  a new `astrum_demo_generation` seeds again) and has to run before demo mode is on. Nobody can sign in there: the
  admin password of the first start is read once by the seed and deleted.
- The Java server still runs on `prod1-astrum1` (`astrum.service`, port 8081, image
  `20261018044844-0da8ef5`, data `/opt/astrum/data`, database `astrum-repository`) as the rollback target,
  frozen at the state of the switch: writes after 06:02 exist only in the Rust server. The rollback (gitops
  patches, copy back with `tools/repository-copy`, which had another name in that commit) and the retirement of the Java container
  (`infra-2-retire-java.patch`) are in `git show 1940681a:docs/migrate/switch-production.md` and next to it in
  that commit. Backups of the Java database and `etc` taken at the switch are in `/opt/astrum-next/backup`.
  The one-off migration tasks of the infra role are removed (infra history: `tasks/next-migrate.yaml`); the
  import is in images up to `next-20261018054030-290bcf3` only.

## Where the work stands
- Done: M0-M4 (the six M4 wave 2 branches `m4-*` are history, do not continue on them), M4c (apt, cargo, composer, conan, go; then alpine, cocoapods, conda, p2, r, pub and Ansible Galaxy,
  one agent and branch `m4c-<fmt>` each, brief `/home/user/wt/M4C2-ENV.md` of that container), M5 (the
  migration, three rehearsals and the production switch of 2026-10-18) and M6 (removal of the Java tree and,
  after the switch, of the Java import; licence MIT; since 2026-10-18 the tree names neither the upstream
  product nor its vendor). Web keys are in Ownlate (all `web.*` keys as of 2026-10-18; stale `web.*` keys
  there are not in the dictionaries).
- Not done: retiring
  the Java container on `prod1-astrum1` (owner's call; the runbook asked for two quiet weeks first),
  renaming `astrum-next` to `astrum` in infra and gitops afterwards.
- Owner deferred (2026-10-18): unknown Bearer tokens answer 401 instead of
  anonymous, uploader and client address visible to readers, task types without a counterpart and cleanup
  `retain`, the Swift upload form and `/v1/lifecycle/phase`. On `docker-prod` (`forceBasicAuth`) the Java
  server challenged with Basic, the Rust server challenges with Bearer.
- Owner to decide, from M4: the Rust SSRF guard also blocks 100.64/10, 0/8, multicast and broadcast, which
  the Java server allowed; unchanged proxy remote URLs are not re-checked on save and unresolvable hosts are
  accepted (the Java server refused both); the HTTP client of the server does not use the environment proxy
  (`HTTPS_PROXY`), only the HTTP settings; the SSRF page exists only in the new UI and is kept out of the
  settings hub; storing uploaded maven checksum files.
- A fresh environment needs: the Rust toolchain of `rust-toolchain.toml`; PostgreSQL for tests
  (`ASTRUM_TEST_DATABASE_URL`; 16 or 18 both work); Node 26 with corepack pnpm for `web/` (Node 25 and newer
  do not ship corepack: `npm install --global corepack`); Chromium for
  Playwright at `/opt/pw-browsers/chromium` or `ASTRUM_E2E_CHROMIUM` (on Ubuntu 26.04 `playwright install`
  refuses the OS, but its downloaded chromium-1140 runs: symlink
  `~/.cache/ms-playwright/chromium-1140/chrome-linux/chrome`); `gh` logged in for workflow dispatch; infra
  and gitops repositories for deploys. Production can be checked from a session only anonymously (status,
  repository and asset listings, downloads, the Docker token flow); never with real credentials.
- Disk: a cloud session has about 40 GB, and one build of every workspace test binary takes about 4 GB.
  Run `cargo test --workspace` in batches of `--test` names and delete the test executables after each batch;
  give each agent its own `CARGO_TARGET_DIR`. A target dir copied with `cp -al` shares the cargo lock files
  (`debug/.cargo-lock`, `.cargo-build-lock`, `.cargo-artifact-lock`) with its source, so recreate them in the
  copy or the builds wait on each other; and rustc rewrites some outputs in place, so the artifacts of the
  workspace crates leak between copies that build different branches: delete everything matching
  `*astrum*` under the copy's `debug/` (and `debug/incremental`) before its first build.
  One `CARGO_TARGET_DIR` shared by several worktrees leaks the same way, because cargo names workspace
  artifacts by their path inside the workspace: give every worktree its own target directory (and
  `CARGO_BUILD_JOBS=3` on the 16 GB Mac), never a shared one.
- Local services after a restart: PostgreSQL `pg_ctl -D /var/tmp/astrum-pg/data -l /var/tmp/astrum-pg/pg.log
  -o '-p 5433 -k /tmp' start` as `postgres` (`/usr/lib/postgresql/<16|18>/bin`).

## Working rules
- Commits: author Roman Khabarov <roman@globalart.dev>
  (`git -c user.name="Roman Khabarov" -c user.email=roman@globalart.dev -c commit.gpgsign=false commit ...`,
  also for cherry-pick and rebase). Plain English, a body that says why. No mention of
  AI tools, no Co-Authored-By or other trailers.
- Commit and pull request titles follow Conventional Commits (owner, 2026-10-20): `type(scope): summary`,
  with `type` one of `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`, `scope` the
  part of the tree (`web`, `api`, `blob`, `mcp`, `monitoring`, `docker`, ...) and the summary imperative and
  lowercase, without a final period, e.g. `feat(monitoring): serve prometheus metrics`. The squash commit
  takes the title of its pull request.
- Commits on `main` must show as Verified (owner, 2026-10-18), and only commits GitHub creates itself do:
  the cloud container signs with a key GitHub does not know (Unverified), an unsigned push shows no badge,
  and the session proxy refuses GraphQL and REST writes of commits. So push the work to the session's
  branch, open a pull request into `main` with the GitHub MCP tools and squash-merge it at once
  (`merge_method: squash`, the commit's own title and body, `expectedHeadSha` the full branch sha); the
  squash commit has Roman as author, GitHub as committer and a valid signature. Then restart the session
  branch from `main` (`git checkout -B <branch> origin/main`, push with `--force-with-lease`). The same for
  infra and gitops. Pull requests are only this vehicle: open, merge, no review.
- Deploy after every change that reaches `main` and touches the Rust server, the web UI, the Dockerfile or
  `LICENSE.txt`/`NOTICE.txt` (the `Server` workflow does not run for other changes, so documentation needs no
  server deploy; the `Docs` workflow publishes `docs/` to https://astrum.globalart.dev on its own):
  1. Wait for the `Server` workflow (GitHub-hosted runners). Its "container image" job prints one line
     `published globalartltd/astrum-repository:<tag>` per tag: first the production tag
     `YYYYMMDDHHMMSS-<sha7>`, then the same image as `next-YYYYMMDDHHMMSS-<sha7>`. It also moves `edge`; a
     pushed `v*` tag publishes `<version>` and `latest`.
  2. In `GlobalArtInc/infra`, set `astrum_next_version` in `infralive/ansible/roles/astrum/defaults/main.yaml`
     to the production tag, commit `chore(astrum): update astrum_next_version to <tag>` as Roman, land it on `main` as
     above. Never put
     a Rust tag into `astrum_version`: that variable still deploys the Java container.
  3. Dispatch `provision.yml` on `main` with inputs `command=apply`, `filter=name=prod1-astrum1`; it runs
     on the self-hosted runners of the private infra repository (7–13 minutes). If OpenTofu init times out,
     re-run the failed jobs once.
- Releases (owner, 2026-10-22: versions start at 3.0.1): a pull request sets the version in `Cargo.toml`
  (`[workspace.package]`, then `cargo update --workspace --offline` for `Cargo.lock`) and `web/package.json`;
  after its squash merge, tag the merge commit `vX.Y.Z` as Roman (annotated) and push the tag. The `Server`
  workflow then publishes `globalartltd/astrum-repository:X.Y.Z` and `latest`, and the `release` workflow checks
  that `Cargo.toml` and `web/package.json` carry the version and creates the GitHub release with notes built from
  the commit titles; deploy production with `astrum_next_version: "X.Y.Z"`.
  Main keeps the released version until the next release pull request raises it.
- Dependabot (`.github/dependabot.yml`, weekly) opens the dependency pull requests; `dependabot-automerge.yml`
  squash-merges one once every check on its head commit is green, deletes its branch and dispatches `Server`
  and `Docs` for the paths it touched, because a merge made with the workflow token starts no push workflows.
  Those images are published but not deployed: the deploy steps above stay manual. A pull request whose
  checks fail (a breaking major, say) simply stays open, and so does one that touches `web/` until the
  `playwright` check of `e2e.yml` has succeeded on its head commit (a missing or skipped run does not count).
  `rust` and a new major of `node` in the Dockerfile are ignored: the toolchain is pinned by
  `rust-toolchain.toml` and the web build targets Node 26.
- Held below the latest release since 2026-12-22: `reqwest` at `=0.13.4` (0.13.5 counts the time the consumer does
  not poll a body against `read_timeout`, so throttled downloads break) and `sea-orm` 1.1 on `sqlx` 0.8 (`sqlx` 0.9
  yields every 5 PBKDF2 iterations during SCRAM: in a release build on a busy runtime one new password
  connection took 0.3 to 10 s instead of milliseconds, measured 2026-12-23, and the pool gives up after 10 s;
  `sqlmig` 0.3 is on sea-orm 2.0 and waits for the same). Every `reqwest::Client` must be given a TLS configuration with
  `tls_backend_preconfigured`, or building it panics. The browser specs run on a pull request only when it
  changes the web dependencies: after other work on dialogs or focus run `corepack pnpm e2e` yourself.
  pnpm refuses packages published less than a day ago, so a lockfile with one fails on a clean machine only.
- Never ask for, print or store passwords, tokens or keys. Clients under test must not reach public hosts
  with credentials (cut them off from the internet).
- Licence attribution lives only in LICENSE/NOTICE, never in file headers. Never copy code from other
  products. Do not name the upstream product or its vendor anywhere in the tree, in identifiers or in
  commit messages (owner, 2026-10-18); describe interfaces by their paths instead.
- Do not relax the SSRF protection for notification webhooks without an explicit request. Do not change
  the mail setup (Mailu, mail1) in infra without a go-ahead.
- Stop processes by pid; never `pkill -f`.
- Answer the owner in Russian; everything in git is in English.

## Layout
- Rust workspace: `Cargo.toml`, `rust-toolchain.toml`, `crates/` (`astrum-server` is the binary; `astrum-api`
  the REST API and the internal UI API; `astrum-content` the repository engine; `astrum-format-<id>` one
  crate per format; `astrum-security`, `astrum-blob`, `astrum-repo`, `astrum-tasks`, `astrum-db` with the
  migrations in `crates/astrum-db/migrations`, and others).
- Web UI: `web/` (`src/app` bootstrap and router, `src/shell`, `src/auth`, `src/api`, `src/ui` component
  layer, `src/i18n`, `src/styles` tokens, `src/areas/<area>/` pages with their `strings/`, `e2e/`
  Playwright specs); `web/README.md` is the how-to for page authors.
- `Dockerfile` and `.dockerignore` at the root build the web UI and the server into the image.
- Docs: `docs/` (install, configure, repositories, formats with one page per format, use, operate, migrate),
  also the VitePress site at https://astrum.globalart.dev (GitHub Pages, DNS CNAME to `globalartinc.github.io`):
  `docs/.vitepress/config.mts` holds the sidebar, `docs/index.md` the home page, `docs/README.md` the index on
  GitHub (excluded from the site); a new page goes into both. Build with `corepack pnpm install --frozen-lockfile
  && corepack pnpm build` in `docs/`; dead links fail the build. The in-app help links go through
  `links.globalart.dev` (the links service in GlobalArtInc/globalart, `platform/links`), whose targets point at the
  site. Tools: `tools/i18n` (Ownlate tooling),
  `tools/repository-copy` (moving data from another server, and the copy back of a rollback), `tools/side-by-side`
  (compares a reference server with this one).
- CI: `.github/workflows/server.yml` (parallel jobs: fmt and clippy; the tests under `cargo nextest` against
  PostgreSQL 16, split into eight shards (`--partition count:N/8`) built without debug info, each on the shared
  rust-cache that only shard 1 writes on `main`; the web checks; the image, built with cargo-chef and a GitHub Actions layer cache that
  only `main` and `v*` tags write, started against PostgreSQL, checked and published; on a pull request it is
  built with the `ci` cargo profile, without LTO, and on `main` and `v*` tags with the full `release` profile; on
  `main` a parallel `image-cache` job builds the `ci` profile into its own `server-image-ci` cache scope, which
  pull requests read; what `main` and the `v*` tags publish is signed with cosign keyless and carries an SPDX SBOM
  and a provenance attestation, checked as `docs/install/container.md` says), `docs.yml` (builds the site,
  publishes it to GitHub Pages from `main`), `i18n.yml`, `codeql.yml` (CodeQL on `main`, weekly and on demand),
  `e2e.yml` (the Playwright specs against a built server on `main`, nightly, on demand and on pull requests that
  change the web dependencies), `release.yml` (on a
  `v*` tag: checks the versions and creates the GitHub release) and `dependabot-automerge.yml`, on `ubuntu-latest`.
  CodeQL does not run on pull requests, and e2e only on those that change `web/package.json`,
  `web/pnpm-lock.yaml` or `web/pnpm-workspace.yaml`, so the checks that the Dependabot merge waits for stay quick
  for everything else.

## Build and test
- Rust, from the root: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `ASTRUM_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5433/postgres cargo test --workspace --locked`
  (the local PostgreSQL trusts local connections; CI uses a PostgreSQL 16 service with a password).
- Web, in `web/`: `corepack pnpm install --frozen-lockfile`, then
  `corepack pnpm lint && corepack pnpm typecheck && corepack pnpm test && corepack pnpm i18n:check && corepack pnpm build`.
  End to end: `ASTRUM_BIN=<copy of the astrum binary> corepack pnpm e2e` (every spec file starts its own
  server on a fresh data dir and database; needs a build of `web/dist`, PostgreSQL and Chromium).
- Local run: `ASTRUM_DATABASE_URL=postgres://... cargo run --bin astrum -- --data-dir <data> --listen
  127.0.0.1:<port> --web-dir web/dist`; the first start writes `<data>/admin.password`. `ASTRUM_URL=http://127.0.0.1:<port>
  corepack pnpm dev` serves the UI with live reload. UI sign-in over REST: `POST /service/rest/internal/session`
  with JSON `{username, password}`.
- Image: `docker build -t astrum-server:local .` from the root.

## Translations (Ownlate)
- User-visible texts live in `web/src/**/strings/`; `en.json` is the source and is written by hand and committed.
  The other `<lang>.json` files are written by `node tools/i18n/i18n.mjs pull` at image build (the `Dockerfile`'s
  `web` stage, token as build secret `ownlate_token`), git ignores them and they must never be committed.
  Run `corepack pnpm i18n:check` in `web/` and `node tools/i18n/i18n.mjs check` after changing them.
- The Ownlate keys are `web.<key>`, plural forms `web.<key>#<form>`. `import ru <file>` rewrites each
  dictionary with only the keys in the file: build the file from `node tools/i18n/i18n.mjs catalogue ru` plus
  the new keys, then import.
- Ownlate project `f1f93c0e-4902-434d-a551-e94ba7e1e304`, file `119d5931-d6cc-4e49-aaa6-ce23ad9b6257`.
  Write source texts first (no language), then Russian with approve=true; keep batches under ~150; a
  "session expired" error may still have applied the write. The CI workflow pulls and checks them when the secrets are set.
- `pull` reads the PUBLISHED release language by language (`/public/v1/ota/<accessKey>/manifest` and `/bundles/<language>`,
  the public key is in `tools/i18n/dictionaries.json`); it needs no token. So after importing or approving texts, create a
  release (`create_release`), or `pull` and CI do not see them. The one-answer `translations-map` endpoint is refused by the
  Ownlate gateway above 4 MiB (the project passed it in November 2026): do not use it.

## Parallel agents (how it worked)
- One worktree per task: `git worktree add -b <branch> /home/user/wt/<name> origin/main`; install
  `web/node_modules` in it (`corepack pnpm install --frozen-lockfile`) or symlink the main checkout's; own
  `CARGO_TARGET_DIR`, port and database.
- Merge with cherry-pick. Typical conflicts: `Cargo.lock` (regenerate it with cargo), the workspace
  dependency list in `Cargo.toml`, `crates/astrum-server/src/formats.rs`, `web/src/app/areas.ts` and
  `web/src/areas/settings/sections.ts`. Never resolve a non-list conflict (whole test blocks) by merging
  lists.
