# Demo data

`seed.py` fills a server with demo content over the REST API, for a test or demo server such as
https://test.astrum.globalart.hu. It needs only Python 3.9 or later and changes nothing that is already
there: a repository, role or cleanup policy with the same name is left as it is, and uploads that the
repository already holds are reported as existing. The only exceptions are the role `demo-viewer` and
anonymous access, which the seed sets on purpose when `ASTRUM_DEMO_VIEWER=1` (see below).

```shell
ASTRUM_URL=https://test.astrum.globalart.hu ASTRUM_USER=admin ASTRUM_PASSWORD=... python3 tools/demo-data/seed.py
```

`ASTRUM_BLOB_STORE` names the blob store of the new repositories (`default` when unset). The user needs
the rights of an administrator.

What it creates:

- hosted, proxy and group repositories for npm (`npm-hosted`, `npm-proxy` of registry.npmjs.org,
  `npm-group`), PyPI (`pypi-hosted`, `pypi-proxy` of pypi.org, `pypi-group`) and Maven (`maven-releases`,
  `maven-snapshots`, `maven-central` of Maven Central, `maven-public`);
- `raw-hosted`, `helm-hosted`, `nuget-hosted`, `docker-hosted`, and proxies of nuget.org
  (`nuget.org-proxy`), Docker Hub (`docker-hub`), the Go module proxy (`go-proxy`) and crates.io
  (`crates-io`);
- the remote caches `turbo-cache` and `nx-cache`, with the cleanup policy `caches-unused-30-days`;
- small packages made on the fly: files in `raw-hosted`, `@demo/hello` and `demo-utils` in npm,
  `demo-hello` in PyPI, `com.example:demo-lib` in Maven, the chart `demo-app`, `Demo.Hello` in NuGet, the
  image `demo/hello` in `docker-hosted`, and an artifact in each cache;
- the role `developers`, which reads everything and publishes to the hosted repositories.

At the end it asks the proxies for a few well-known packages, so that they hold some cached content when
the server can reach the internet; a proxy that cannot is reported and left empty. A step that fails is
marked `--` in the output and does not change the exit status; only missing or refused credentials do.

## Read-only demo stand

With `ASTRUM_DEMO_VIEWER=1` the seed goes on to open the server to visitors who do not sign in, for a public
demo stand that refuses every change. Any other value, or none, leaves this part out.

Run it only against a server that exists for the demo. The role `demo-viewer` reads every repository on the
server: the ones that were there before the seed, the ones it creates and, after a later run, the ones added
since, because every run adds the read privileges of the repositories it finds. Everything stored on the
server becomes readable by anyone who reaches it.

Run the seed before demo mode is switched on (`demo` in `docs/configure/runtime.md`): a server in demo mode
refuses every write, those of the seed included.

Each upload records who made it and from which address, and visitors read both as `uploader` and
`uploaderIp` in the components, assets and search results. Run the seed from a place whose address is no
secret, such as the server itself with `ASTRUM_URL=http://127.0.0.1:8081`.

In this order it:

1. adds content for the administration pages: the users `alice` and `bob` (role `developers`), the content
   selector `demo-docs` (`path =^ "/demo/docs/"`, which matches the uploaded `/demo/docs/readme.txt`), the
   privilege `demo-docs-read` to read it in `raw-hosted`, the
   routing rule `demo-block-internal` (mode `BLOCK`) and the task `demo-compact-blobs`, which compacts the
   blob store `ASTRUM_BLOB_STORE` and runs only when started by hand;
2. sets the header banner "Demo stand: read-only, nothing you do here is saved." through the `UI: Branding`
   capability, unless a branding capability exists already;
3. creates the role `demo-viewer`, or brings an existing one back to exactly this set, taken from the
   server's own privilege list: the built-in privileges that only read the domains `search`, `selectors`,
   `privileges`, `roles` and `tasks`, and the built-in repository view privileges whose actions are only
   `READ` or `BROWSE`. Nothing else goes in: no other type of privilege and no other domain, including
   one that a later version of the server adds. The list must be a well-formed non-empty array that holds
   the browse and read privileges of every demo repository, or the run stops here. The chosen names are
   printed;
4. adds the user `carol` with the role `demo-viewer`;
5. gives the built-in user `anonymous` the role `demo-viewer` alone, in place of its earlier roles, and then
   turns anonymous access on for that user. It reads back the user's roles, the anonymous access settings
   and what the server shows a visitor without credentials, and expects `demo-viewer` and no permission but
   `read` and `browse` on the five domains above and on repository content.

Anonymous access comes last so that a run that stops early leaves it as it was. When anything goes wrong in
step 5, a refused check as well as a network error, a timeout or Ctrl-C, the seed first puts the anonymous
access settings back and reads them back. Only when they read back as they were before the run, or read back
closed, does it give the user `anonymous` its earlier roles again, and it reads those back too. Otherwise it
leaves the user with `demo-viewer` alone, the narrowest state it can leave. The last line names the reason and
the state the rollback left, for example `rollback failed: anonymous access is OPEN as the user anonymous with
the roles demo-viewer`.

The passwords of `alice`, `bob` and `carol` are random, never printed and never stored: nobody can sign in
as them until an administrator sets a new one.

The steps 1, 2 and 4 are best effort like the rest of the seed. When step 3 or 5 fails, or the demo part
breaks off, the seed exits with a non-zero status and the reason on the last line, so a deployment can refuse
to go live half-seeded. A second run finds the demo objects in place, leaves them as they are and exits with 0.

```shell
ASTRUM_URL=http://127.0.0.1:8081 ASTRUM_USER=admin ASTRUM_PASSWORD=... ASTRUM_DEMO_VIEWER=1 python3 tools/demo-data/seed.py
```

What a visitor sees: the repositories and their content (the browse tree, the files, components and
assets), search, the roles, the privileges, the content selectors and the tasks. The repository list also
shows the remote URL of every proxy, with any user name and password written into the URL, so keep the
credentials of a proxy in its HTTP authentication settings, which visitors do not see. Closed to visitors:
the settings (the HTTP proxy and e-mail among them), customers and their tokens, users, blob stores,
replication, the configuration of the repositories, routing rules, cleanup policies, notifications, the audit
log and the logs.

The proxy repositories get their cached content from the seed run itself (the requests at the end of the
first part), and a server in demo mode, a separate setting of the server, no longer fetches from the remotes,
so what the seed cached is all that visitors find in the proxies.
