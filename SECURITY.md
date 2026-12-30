# Security policy and threat model

## Data boundary

Projects and shared company evidence live in local SQLite files. Public research
makes network requests. There is no hosted inference, telemetry or cloud sync.
On Unix, startup restricts the active workspace, project folders and SQLite
files, including existing journals, to the owner. The directory mode is 0700
and the file mode is 0600. These permissions do not encrypt the data.

Contact exports and diagnostics go to the app’s `exports` folder. Full project
backups go to the separate `Prospecting Workbench Backups` folder beside the
app data folder. New export files use the same owner-only permissions.
Diagnostics include platform and version information, counts and local model
availability. They exclude records, job text, addresses, model messages and URLs.
Backups, contact files, legacy workspaces and private evaluation runs can
retain identifying information after a project is cleared. Review and remove
unneeded copies separately. Protect backups with encrypted storage.

Live evaluation in CI discards evaluator output and publishes only validated
numeric counts and durations after success. Keep all raw evaluation files
out of issues, releases and shared folders.

## Web content boundary

The crawler accepts only public HTTP/HTTPS content on standard ports. It blocks credentials in URLs, local/special hosts, private and non-routable IPs, unsafe redirects, active content, unsupported media, and responses over 2 MB. Redirect targets are revalidated. Robots exclusions and `Retry-After` are honored, and robots.txt is always read before the pages it governs. Raw markup is used only to fingerprint known technologies from attribute values and is then discarded. Sanitized page text (active and hidden content removed, at most 160 lines) is cached locally for 24 hours of reuse and purged after 7 days or with its account, so repeat searches and re-scoring need no new requests. Cached text is used only for deterministic matching and is never sent to the model.

The public client uses a resolver that refuses a lookup if any address is
private or non-routable. The crawler connects to the validated addresses.
Both clients ignore environment proxies so a proxy cannot resolve destinations
for them. Networks that require a proxy may block discovery.

Optional SearXNG receives queries. The app checks the configured origin before
saving and before use. Only loopback accepts HTTP. Remote instances require
HTTPS. Embedded credentials, paths, query strings and fragments are rejected.
Manually opened browser links pass the public URL checks on scheme, host,
credentials and port. The user's browser handles its own DNS and redirects.

Ollama and a configured loopback SearXNG are narrow, explicit exceptions, reached through a separate client that is never given a URL taken from fetched content. Its result URLs still pass the public-URL validator before import.

## Model boundary

The local model receives sanitized page excerpts enclosed as untrusted quoted evidence. It has no tool, network, or filesystem access. The model cannot construct source queries or numeric fit scores. While a plan is being edited it may suggest qualification rules from the user's own description, never from page content; suggestions are plain keyword phrases sanitized like any user edit, their points are set in code, and they apply only once the user starts the search. Technology evidence is written only from a static fingerprint table, never from page text. source categories are selected from a curated ontology and scoring is deterministic application code. Structured output, evidence IDs, word limits, hard gates, and a second verification pass are enforced before an artifact is stored. Unsupported claims are removed only when an exact draft substring can be removed safely; otherwise publication is blocked.

OpenStreetMap discovery uses bounded, curated Overpass queries. Arbitrary model-generated Overpass is rejected. When every Overpass server fails, the same records are read through Photon and the OpenStreetMap API, using the same curated tags and bounded regions and at most four lookups per search; the answers pass through the same parser and checks. Public Nominatim is not used for systematic POI enumeration.

## Reporting

Do not include real prospect data in a public report. Provide a minimal fixture, platform/version information, and the relevant error or safety behavior through the repository’s private security-reporting channel when one is available.
