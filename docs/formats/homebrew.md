# Homebrew

A Homebrew repository is a proxy only. `brew` downloads a signed index of all formulae and the
bottles (the prebuilt packages) from the internet; a proxy of it serves both from this server, so that
developer machines and CI on a closed network can run `brew install`. Its remote URL is
`https://formulae.brew.sh/api`, and it applies to the index only; the bottles always come from the
`homebrew/core` namespace of `https://ghcr.io`, which is fixed in the server.

There is no hosted or group form. Homebrew verifies the signature of every index file with a key
shipped in `brew` and has no switch to turn that off, so the proxy passes the files on byte for byte
and an own formula could not be added to them. Own formulae live in a git tap.

Point `brew` at the repository with two variables:

```shell
export HOMEBREW_API_DOMAIN=https://astrum.example.com/repository/brew/api
export HOMEBREW_ARTIFACT_DOMAIN=https://astrum.example.com/repository/brew
export HOMEBREW_ARTIFACT_DOMAIN_NO_FALLBACK=1
brew install jq
```

`HOMEBREW_API_DOMAIN` is where `brew` reads the index (`api/formula.jws.json`,
`api/internal/packages.<tag>.jws.json` and the other `.jws.json` files). `HOMEBREW_ARTIFACT_DOMAIN`
replaces `https://ghcr.io/`, so `brew` asks this server for `v2/homebrew/core/<formula>/blobs/sha256:<digest>`
and for the manifest of the bottle, `v2/homebrew/core/<formula>/manifests/sha256:<digest>`.
`HOMEBREW_ARTIFACT_DOMAIN_NO_FALLBACK=1`
keeps `brew` from going to ghcr.io when this server fails, which would hide a broken repository. It
covers the bottles only: the index has no such switch (see below).

`HOMEBREW_BOTTLE_DOMAIN` is not supported. It switches `brew` to flat file names built from the
formula name and version, which the server could map to a bottle only by guessing where the name ends
and the version begins; the content-addressed paths of `HOMEBREW_ARTIFACT_DOMAIN` give the same result
without guessing.

## What the proxy serves

Only these paths are ever sent to a remote; everything else is `404 Not Found`, so the repository
cannot be used to reach other addresses:

| Path | Fetched from | Kept |
| --- | --- | --- |
| `api/<name>.jws.json` and `api/internal/<name>.jws.json`, with `<name>` of `a-z`, `0-9`, `_` and `.` | the remote URL of the repository | for the metadata max age of the repository |
| `v2/homebrew/core/<image>/manifests/<tag>` | `https://ghcr.io/v2/homebrew/core/...` | for the metadata max age |
| `v2/homebrew/core/<image>/manifests/sha256:<digest>` | `https://ghcr.io/v2/homebrew/core/...` | for good: the manifest is named by its digest |
| `v2/homebrew/core/<image>/blobs/sha256:<digest>` | `https://ghcr.io/v2/homebrew/core/...` | for good: a blob is named by its digest |

An image is the formula name in one or two segments (`jq`, `openssl/3`), each of `a-z`, `0-9`, `.`,
`_` and `-`. A tag is a plain name of letters, digits, `.`, `_` and `-`; a digest is `sha256:` and 64
lowercase hexadecimal digits, and any other reference is `404 Not Found`. Manifests and blobs are
fetched with the anonymous pull token of ghcr.io, and blobs follow its redirect to the download network
without that token. The SHA-256 of a blob, or of a manifest asked for by its digest, must equal the
digest in its path: one that does not is not stored and answers `502 Bad Gateway`. Index files and
manifests are stored with the bytes and the `Content-Type` of the remote, and a query string on a
request is not passed on.

Casks download from the sites of their vendors and building a formula from source fetches its upstream
sources: neither goes through this repository. Only the `homebrew/core` bottles are proxied, not those
of other taps.

## Access

`brew` sends no credentials when it reads the index, so the repository has to allow reading by the
anonymous user (see [anonymous access](../configure/authentication.md#anonymous-access)) at least for the
`api/` paths, or only your network must reach it. For the bottles a repository that is not anonymous can
be read with an access token: `brew` sends `HOMEBREW_DOCKER_REGISTRY_TOKEN` as a bearer token, and
`HOMEBREW_DOCKER_REGISTRY_BASIC_AUTH_TOKEN` (the base64 of `user:token`) as basic authentication.

```shell
export HOMEBREW_DOCKER_REGISTRY_TOKEN=<access token>
```

Allowing anonymous reads means that anyone who can reach the repository can make it download and keep
bottles from `homebrew/core`: the paths are fixed and every blob is checked against its digest, but the
storage fills with whatever is asked for. Keep such a repository inside your network, or put a limit on
the blob store.

The repository answers `GET` and `HEAD` only (a `HEAD` for a bottle that is not cached fetches it, as a
`GET` does); a cached file is removed from the web interface or through the components API.

## Checked with brew

Checked on 2026-11-29 with Homebrew 7.0.16 (macOS, Apple silicon) against a local server over plain
HTTP, with an isolated `HOMEBREW_CACHE` and `HOMEBREW_NO_AUTO_UPDATE=1`. Nothing was installed:
only `brew info` and `brew fetch --formula --force` ran, with the three variables from above and
anonymous reads allowed on the repository.

What works:

- `brew info jq` downloads `api/internal/packages.arm64_golden_gate.jws.json` through the proxy; `brew`
  accepts it (it verifies the signature itself) and prints the formula.
- `brew fetch --formula --force jq` and `brew fetch --formula --force openssl@3` end with exit status 0.
  For each formula `brew` asks for the manifest of the bottle by its digest,
  `v2/homebrew/core/jq/manifests/sha256:<digest>` (`openssl/3/manifests/sha256:<digest>` for `openssl@3`),
  and then for the bottle at
  `v2/homebrew/core/jq/blobs/sha256:<digest>`. The proxy keeps both, each under the SHA-256 its path
  names, and the manifest with the `Content-Type` `application/vnd.oci.image.manifest.v1+json` of
  ghcr.io.
- A second `brew fetch --formula --force` of a bottle the proxy has kept is answered from the stored
  blob (the download count of the asset grows and its creation time does not change).

ghcr.io answers `404 Not Found` to a request for a manifest by its digest whose `Accept` names only the
OCI index type, so the proxy asks for a manifest by digest with both the OCI index and the OCI image
manifest types. `brew install` was not run in this check.

Things to know when you try it:

- If the repository fails, `brew` reads the index from `https://formulae.brew.sh/api` instead and says
  nothing: `brew info jq` with `HOMEBREW_API_DOMAIN` pointing at a repository that does not exist still
  printed the formula. `HOMEBREW_ARTIFACT_DOMAIN_NO_FALLBACK` does not cover the index, so to see
  whether the proxy served it, look at the repository's assets or the request counters (see
  [monitoring](../operate/monitoring.md)).
- The first request for an index file that the proxy has not kept yet is slow, because the proxy sends
  nothing until it has the file from the remote (`api/internal/packages.arm64_golden_gate.jws.json` is about
  17 MB and a plain `curl` got its first byte after 13.6 seconds). `brew` gives up on a transfer that is
  slower than 100 bytes per second for 5 seconds (its `HOMEBREW_CURL_SPEED_LIMIT` and
  `HOMEBREW_CURL_SPEED_TIME`), so on a cold proxy `brew info jq` still printed the formula, without any
  message, from its fallback to `formulae.brew.sh`, and the proxy kept nothing. Warm the proxy first, for
  example with `curl -o /dev/null https://astrum.example.com/repository/brew/api/internal/packages.<tag>.jws.json`
  for the tag of your platform (`arm64_golden_gate` here); afterwards `brew` is served by the proxy,
  which was seen in the repository's assets and in the request counters.
- `brew` reads `api/internal/packages.<tag>.jws.json` for the tag of its platform.
