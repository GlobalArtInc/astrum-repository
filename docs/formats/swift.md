# Swift

Swift Package Manager resolves packages from a registry by identifier, `scope.name`, since Swift 5.7 and
publishes to one since Swift 5.9:

```shell
swift package-registry set --global https://astrum.example.com/repository/swift-group/
swift package-registry login https://astrum.example.com/repository/swift-group/ --username ci-deployer
```

and in `Package.swift`: `.package(id: "mona.LinkedList", from: "1.1.0")`. Add `--scope mona` to `set`
to use the registry only for one scope. Publish from the package directory to a hosted repository, or to
a group whose `writableMember` (set over the REST API) is hosted; `package-metadata.json` next to
`Package.swift` becomes the
release metadata:

```shell
swift package-registry publish mona.LinkedList 1.1.0 \
  --url https://astrum.example.com/repository/swift-hosted/
```

Swift only uses HTTPS registries. For a server on plain HTTP add `--allow-insecure-http` to `set` and
`publish`; `login` always switches to HTTPS, so put the credentials into `~/.netrc` instead
(`machine astrum.example.com login ci-deployer password …`). A Swift proxy caches another Swift registry;
its remote URL is the registry's base URL, the address you would give `swift package-registry set`. Identifier
lookups (`swift package resolve --replace-scm-with-registry`) work for releases whose metadata lists
`repositoryURLs`; a proxy passes them on to its remote.

## Proxy

A proxy asks its remote with the registry's media types (`application/vnd.swift.registry.v1+json`, `+swift` and
`+zip`) and answers in the same format as a hosted repository:

| Path | Asked of the remote | Kept |
| ---- | ------------------- | ---- |
| `<scope>/<name>` | the release list | as `<scope>/<name>.json`, asked again after the metadata max age |
| `<scope>/<name>/<version>` | the release metadata | as `<scope>/<name>/<version>.json`, asked again after the content max age |
| `<scope>/<name>/<version>/Package.swift` | the manifest; a `Package@swift-<x>.swift` the manifest's `Link` header names is asked as `Package.swift?swift-version=<x>` | for good |
| `<scope>/<name>/<version>.zip` | the source archive | for good |
| `identifiers?url=<url>` | the same lookup | as `-identifiers/<url in base64url>`, asked again after the metadata max age |

- Every registry link the proxy answers points at the proxy: the release URLs of the list, the `latest-version`,
  `successor-version` and `predecessor-version` links, the alternate manifests and the redirect of a `swift-version`
  without a manifest of its own. They are built from the proxy's own address; the URLs in the remote's answers and in
  its `Link` headers are never passed on. The `canonical` and `alternate` links of a release list come from the
  `repositoryURLs` of the latest release, as in a hosted repository. The `metadata` of a release (description,
  `licenseURL`, `readmeURL`, `repositoryURLs`, author) is passed on as the remote wrote it.
- What the remote answers is checked before it is used. A release list needs a `releases` object; releases with a
  `problem` (a removed release, say) and keys that are not semantic versions are left out. Release metadata must be
  that of the release asked for, name its source archive with a SHA-256 `checksum` and, when it is signed, carry a
  readable signature. A manifest must be UTF-8 text of at most 1 MiB that starts with its `swift-tools-version`, and
  a `Content-Disposition` the remote sends with it must name the file asked for. A lookup needs an `identifiers` array,
  of which only valid identifiers are used. A release list may be 16 MiB, release metadata 4 MiB and a lookup 1 MiB.
  An answer that fails is not kept and is answered 502.
- A source archive is kept only when its SHA-256 matches the `checksum` of its release metadata and the
  `Digest: sha-256=` header the remote sent with it, when there is one; it may be at most 512 MiB. An archive that does
  not match is thrown away and answered 502, and the next request asks the remote again. The `Digest` header the proxy
  answers is that of the archive it keeps.
- A 404 or 410 of the remote is answered 404 and never kept as a file; for release lists, release metadata and lookups
  it is remembered in the repository's negative cache. When the remote fails or cannot be reached, a release list or
  release metadata the proxy already keeps is served even after its max age, and a kept manifest or archive never
  needs the remote again. Delete a kept file, such as `<scope>/<name>.json`, to have it asked again. Manifests and
  archives are never asked again on their own, so if a remote ever changes a release it has already published,
  an administrator deletes the kept manifest or archive of that release.
- The proxy sends the credentials of its HTTP client settings, and only to the origin of its remote URL. Redirects
  of the remote are followed, each one under the SSRF protection of the server.
- Publishing to a proxy answers 405. A lookup of a URL longer than 1024 bytes is not passed on.
- Scopes and names are case-insensitive, as in a hosted repository: once a proxy keeps a manifest or archive of a
  package, it answers every spelling of the package from the spelling it kept first, and asks its remote with that
  spelling.

## Group

A package that a hosted member holds, in any spelling, is never asked of the proxies in the group: its release list,
releases, manifests and source archives come only from the hosted members, so a proxy can neither shadow nor extend a
package you publish. For any other package the release list of a group is the union of the versions of its members,
and a release, a manifest or a source archive comes from the first member in the group's order that has it. A lookup
gathers the identifiers of every member but leaves out an identifier a proxy names when a hosted member holds that
package. A proxy member whose remote fails is skipped. A group takes publishes when its `writableMember` is a hosted
repository.
