# Upgrade

Upgrades are one-way: on start the new version brings the database schema up to date. An older version
cannot run against a migrated database, so the way back is a restore from backup.

## Procedure

1. Read the release notes of every version between the running one and the target.
2. [Back up](backup-restore.md) the database, the blob stores and the secrets key.
3. Stop the server and wait until it has exited. On SIGTERM it finishes in-flight requests, stops its
   tasks and saves its download counters; give it up to three minutes. With several servers on one
   database, stop all of them.
4. Change the version:
   - container: change the image tag, for example
     `globalartltd/astrum-repository:20261018120000-3fa9c1e` (see
     [the tags of the image](../install/container.md));
   - built from source: install the new binary and web interface next to the old ones and point the
     service at them. The data directory stays where it is.
5. Start the server and follow the log. The migrations it applies are logged as they run. To apply
   them before serving, run `astrum migrate` with the new version first.
6. Check **Settings → Support → Metrics and Health**, sign in, and download a few artifacts from hosted
   and proxy repositories.

Never run two versions against the same database at the same time: servers that start together are
safe, because migrations run under a database lock, but a server of the old version does not understand
the new schema.

## Rolling back

Stop the server, restore the backup taken in step 2 and start the previous version.

## Upgrade notes

### 3.2.1

This is a security release: install it on every server that people open in a browser. The update needs no
steps of its own and does not change the database.

A file stored in a repository could run scripts with the session of the signed-in user who opened its
address. Files are now served with `Content-Security-Policy: sandbox` and `X-Content-Type-Options: nosniff`.
What can change on an existing installation:

- An HTML page opened straight from a repository, for example from a raw repository whose content disposition
  is `inline`, is shown without its scripts and forms. Publish interactive sites and reports from a web server
  on another domain.
- Package managers and other command-line clients ignore these headers and work as before.

### 3.2.0

The update needs no steps of its own and does not change the database. What can change on an existing
installation:

- The new capability **Downloads: Limits** can limit artifact downloads by the request rate of one client
  address, by the number of concurrent downloads and by the bandwidth of the server, and a refused download
  answers `429` with `Retry-After`. All four limits default to `0`, which turns them off, so nothing changes
  until an administrator sets one; see [download limits](../configure/capabilities.md#downloads-limits).
- The repository lists and the summary of a repository leave a user name and password in the address of a
  proxy repository out for users who may not read the settings of that repository, anonymous visitors
  included. Move such credentials from the address into **Authentication** of the repository, where the
  password is stored sealed and never shown again.
- On a stand in the read-only [demo mode](../configure/runtime.md#demo-mode) the sign-in screen no longer
  shows a form, because nobody can sign in there.

### 3.1.0

The update needs no steps of its own, but it is the largest since 3.0, and the schema change is one-way:
the server applies 27 migrations at start, so [back up](backup-restore.md) the database first. The
release brings replication, promotion between repositories, two-factor sign-in with passkeys, repository
quotas and usage history, vulnerability and image scanning, customers with expiring tokens and share
links, more formats, and the read-only [demo mode](../configure/runtime.md#demo-mode). What can change
on an existing installation:

- Failed Basic sign-ins are counted after the credential check, at most 64 checks of one user from one
  address run at once, and the block starts after 73 failures.
- Docker tags that exist already are not scanned by the update itself. Run the task `scan.repository`
  once; see [image scanning](../repositories/image-scanning.md).
- Notification channels get four new events (promoted, vulnerability found, download blocked, cooldown
  released). A channel that you create from now on has the three security and cooldown ones off.
- Alerts about the fill forecast of blob stores start by themselves, looking 14 days ahead; the setting
  `forecastDays` set to 0 turns them off, see [monitoring](monitoring.md).
- Requests with doubled slashes or dot segments in the path are judged by the routing rules on the path
  the server serves, not on the one that was typed, and accounts of an identity provider no longer act
  as local users of the same name.
- Accounts of OpenID Connect and LDAP can hold personal access tokens only when the server option
  `external_tokens` is on; it is off by default.

### 3.0.4

The update needs no steps of its own and does not change the database. The header of the web interface
has a link to the project on GitHub with the number of its stars. The server fetches the number from
`api.github.com` through the [HTTP settings](../configure/outbound-http.md), and the
[SSRF protection](../configure/outbound-http.md#ssrf-protection) applies to the request. Where the server
cannot reach GitHub, for example in a closed network, the link shows without a number; nothing else is
affected.

### 3.0.3

The update needs no steps of its own and does not change the database. System Information and the
support ZIP no longer report an `edition`: there is a single edition, and it is open source. A script
that reads `astrum-status.edition` from `/service/rest/atlas/system-information` gets nothing there now.

### 3.0.2

The update needs no steps of its own; the server adds one table to the database at start. Some settings
that were saved before but had no effect now work, which can change what an existing installation does:

- A task with a **Notification Email** sends email after its runs, as its **Send Notification** setting
  says, once an email server is set up; see [tasks](tasks.md).
- LDAP servers and OpenID Connect with the truststore option on trust the certificates under
  **Settings → Security → SSL Certificates** besides those of the system; see
  [SSL certificates](../configure/ssl-certificates.md).
- Servers that share a database pick up changes of users, roles, realms and blob stores made on another
  server within seconds instead of at their next start; see [nodes](nodes.md).

### 3.0

Version 3.0 is a new server written in Rust, with a new web interface. It replaces the 2.x line, which
ran on the Java virtual machine and an embedded or external database. It cannot be installed over a 2.x
data directory or database: the data is moved with the migration tools, see
[move from another repository server](../migrate/from-another-server.md). What changes for clients and
administrators:

- Repository URLs, the Docker `/v2/` API and the REST API under `/service/rest/v1` keep their paths and
  JSON shapes. The older URLs under `/content/` and `/service/local/` still work.
- The web interface uses plain paths (`/browse/...`, `/admin/...`, `/settings`). Old links with a hash,
  such as `#browse/...`, are redirected.
- PostgreSQL is required; there is no embedded database.
- Settings that lived in `astrum.properties`, the JVM options and `astrum-store.properties` are replaced
  by `astrum.toml` and environment variables, see [runtime configuration](../configure/runtime.md). The
  container listens on 8081, runs as uid 200 and keeps its data in `/astrum-data`, as before.
- The scripting API (`/service/rest/v1/script`) and Groovy tasks are gone.
- Prometheus metrics at `/service/metrics/prometheus` are off until the capability **Metrics:
  Prometheus** is created, and their names are new; see [monitoring](monitoring.md#prometheus-metrics).
