# Security policy and threat model

## Data boundary

Prospecting data is stored only in the local SQLite application database. There is no application server, account system, telemetry, cloud sync, or hosted inference. Exports are written to a local `exports` directory and may contain sensitive sales research; users must protect them accordingly.

## Web content boundary

The crawler accepts only public HTTP/HTTPS content on standard ports. It blocks credentials in URLs, local/special hosts, private and non-routable IPs, unsafe redirects, active content, unsupported media, and responses over 2 MB. Redirect targets are revalidated. Robots exclusions and `Retry-After` are honored, and robots.txt is always read before the pages it governs. Raw markup is used only to fingerprint known technologies from attribute values and is then discarded. Sanitized page text (active and hidden content removed, at most 160 lines) is cached locally for 24 hours of reuse and purged after 7 days or with its account, so repeat searches and re-scoring need no new requests. Cached text is used only for deterministic matching and is never sent to the model.

DNS rebinding is closed at the connection. The client that reaches public hosts takes its addresses from one resolver (`PublicOnlyResolver` in `safety.rs`), which refuses a lookup if any answer is private or non-routable, so the addresses that pass the check are the addresses connected to; there is no second resolution to disagree with the first. A test resolves a hostname to a local listener and asserts the listener never sees a connection. One limit remains: if an HTTP proxy is configured through environment variables, the proxy resolves destination hosts and this guard cannot see its answers.

Ollama and a configured loopback SearXNG are narrow, explicit exceptions, reached through a separate client that is never given a URL taken from fetched content. Its result URLs still pass the public-URL validator before import.

## Model boundary

The local model receives sanitized page excerpts enclosed as untrusted quoted evidence. It has no tool, network, or filesystem access. The model cannot construct source queries or numeric fit scores. While a plan is being edited it may suggest qualification rules from the user's own description, never from page content; suggestions are plain keyword phrases sanitized like any user edit, their points are set in code, and they apply only once the user starts the search. Technology evidence is written only from a static fingerprint table, never from page text. source categories are selected from a curated ontology and scoring is deterministic application code. Structured output, evidence IDs, word limits, hard gates, and a second verification pass are enforced before an artifact is stored. Unsupported claims are removed only when an exact draft substring can be removed safely; otherwise publication is blocked.

OpenStreetMap discovery uses bounded, curated Overpass queries. Arbitrary model-generated Overpass is rejected. When every Overpass server fails, the same records are read through Photon and the OpenStreetMap API, using the same curated tags and bounded regions and at most four lookups per search; the answers pass through the same parser and checks. Public Nominatim is not used for systematic POI enumeration.

## Reporting

Do not include real prospect data in a public report. Provide a minimal fixture, platform/version information, and the relevant error or safety behavior through the repository’s private security-reporting channel when one is available.
