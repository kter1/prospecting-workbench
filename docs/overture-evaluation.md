# Overture Places regional sample

The Denver and Phoenix samples both yielded more website listings than the
[0.2.1 baseline](upgrade-and-rollback.md#acceptance-baseline) at the same
50-candidate cap for a 10-result search. This measures the supply of websites
to check. It leaves page access, ownership, published contacts, product fit,
headcount and qualification untested.

| AI receptionist audience | Baseline candidates / websites | Overture candidates / websites | Overture websites if prioritized |
| --- | ---: | ---: | ---: |
| Denver plumbers | 31 / 18 | 50 / 40 | 43 |
| Phoenix HVAC | 50 / 22 | 50 / 46 | 50 |

The Overture samples cover four central row groups per metro. A dense area
can overstate coverage elsewhere. Neither source is a complete directory.
The last column moves records with websites to the front before deduplication
and truncation. The middle result uses file order.

## Reproduce the discovery comparison

Use [Overture Maps Places](https://docs.overturemaps.org/guides/places/) from
[release 2026-12-16.0](https://stac.overturemaps.org/2026-12-16.0/places/place/collection.json).
The 2026-12-27 check used PyArrow 21.0.0 and HTTP byte ranges on the AWS
GeoParquet assets. Follow the collection's item links and read the following
zero-based row groups in order. Their coordinate extrema fall wholly inside
the corresponding metro boxes in `src-tauri/src/regions.rs`.

| Audience | STAC item | Row groups | Required taxonomy.primary | Rows in category | Eligible rows |
| --- | --- | --- | --- | ---: | ---: |
| Denver | `00002` | 291, 294, 300, 301 | `plumbing` | 86 | 53 |
| Phoenix | `00001` | 210, 211, 216, 217 | `hvac_service` | 97 | 59 |

1. Read only `taxonomy.primary`, `operating_status`, `confidence`, `websites`
   and `names.primary` using `ParquetFile.read_row_group` with prefetch off.
   Keep the exact category, status `open`, confidence at least 0.75, and a name
   with at least one ASCII letter or digit.
2. Take the first HTTP(S) website with a dotted host. Lowercase the host,
   remove a leading `www.`, and skip these domains and subdomains. Keep the
   candidate even when it has no website.

   ```text
   facebook.com instagram.com yelp.com twitter.com x.com linkedin.com
   yellowpages.com mapquest.com google.com angieslist.com angi.com
   nextdoor.com youtube.com tiktok.com bbb.org homeadvisor.com thumbtack.com
   ```

3. In record order, skip a row when its normalized name or nonempty website
   host has already been retained. Normalize names by lowercasing and keeping
   only ASCII letters and digits. Stop at 50 retained rows per audience.
   For the last column, first apply a stable sort placing sites first.

The successful cached ranges totaled 8.87 MB across both areas, including
Parquet metadata. The first footer requests timed out. Smaller ranged retries
succeeded. Transfer size excludes failed attempts and the tooling. The test
used no email or phone columns and contacted no candidate websites.

## Decision

Keep this source experimental. Compare the same 50-candidate cap **and** the
75-second site research budget on independently selected areas before adding
an adapter. Record new domains after deduplication against the existing
sources, failures, verified routes and reviewer-approved matches. Preserve
[Overture attribution](https://docs.overturemaps.org/attribution/) and source
provenance in any implementation.
