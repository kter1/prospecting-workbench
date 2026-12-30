# Overture Places discovery

Prospector reads the free [Places release for 2026-12-16.0](https://stac.overturemaps.org/2026-12-16.0/places/place/collection.json)
for supported US markets. The same adapter serves trades, clinics, law firms,
restaurants and other [mapped categories](../src-tauri/src/overture/taxonomy.rs).
It checks each [taxonomy](https://docs.overturemaps.org/guides/places/taxonomy/)
path against the approved original markets before any related markets. A record
needs a valid identifier and name, a US location within scope, open status and
a source confidence of at least 0.75. A website is optional. The listing alone
cannot verify company size, buyer interest or a contact route.

## Reproduce the connector checks

Run from the repository root. The three ignored checks use public network data.

```sh
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib overture
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib live_overture -- --ignored --nocapture --test-threads=1
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib live_wa_active_businesses -- --ignored --nocapture
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib live_registry_feasibility -- --ignored --nocapture
```

On 2026-12-28 the national check, before the addition of optional phone
columns, read 32 row groups in 8 pages and
received 2,310 open US listings for plumbing and HVAC across 28 states.
Of these, 2,126 had a previously unseen normalized business name and either
no domain or a previously unseen domain. That included 1,292 HVAC and
834 plumbing listings. The check transferred 51,024,211 bytes in 18.7 seconds
with a cold cache. These are **connector counts** from one machine. The
application performs additional identity matching, research and qualification.
The test stops after crossing 2,000 and does not measure nationwide completeness.

## Washington contractor discovery

For US searches that include Washington and an approved plumbing or HVAC
market, Prospector can read the state's free
[Labor & Industries contractor register](https://data.wa.gov/Labor/L-I-Contractor-License-Data-General/m8qx-ubtq)
alongside Places. The two sources overlap. Adding their counts would overstate
coverage. The register describes a mailing location. It cannot establish the
service area, headcount, customer demand or availability of an office line.

An isolated check of the Rust adapter on 2026-12-28 returned **2,206 distinct
Washington business IDs** in 12 pages, including 1,672 plumbing and 534 HVAC
businesses. It took 1.11 seconds and transferred 428,623 response bytes on one
machine. Of these businesses, 2,195 had a usable number format and no detected
conflicting operator for that line in the extract. No numbers were called.
Repeating the check for Seattle metro and Spokane used the same in-memory
extract and returned 126 and 94 businesses respectively. These are connector
counts before other sources, project exclusions, research and qualification.

* The fixed query requests active Washington LLCs, corporations, partnerships
  and LLPs. It excludes individual registrations and requests no principal
  names. Prospector checks the effective and expiration dates, maps
  [plumbing](https://lni.wa.gov/licensing-permits/plumbing/plumber-certification/index)
  codes 01, 02 and 04 and requires the
  [HVAC/R specialty SM](https://www.arts.lni.wa.gov/forms-publications/F625-001-000.pdf#page=6)
  on construction registrations. Pump-only, well-only and backflow-only
  licenses do not establish general plumbing service.
* The license number identifies the evidence. A nine-digit Washington
  [Unified Business Identifier](https://lni.wa.gov/licensing-permits/plumbing/licensed-plumbing-contractor/licensing-requirement-faqs)
  identifies the business. Location filtering comes first. A business with
  multiple trades counts once under the first applicable approved category.
  Named metros rely on known city aliases and can miss suburbs. Other city
  searches require an exact normalized mailing city.
* Each checkpoint stores the last business ID, a scope signature and a
  fingerprint of eligible IDs and licenses. A changed set on resume triggers
  a warning because earlier additions may require another pass. Discovery
  and passive checks share the same six-hour in-memory snapshot. A request
  that exceeds 8 MiB or 10,000 rows fails visibly.

## Listings without websites

An earlier feasibility check took the first ten distinct normalized names
without websites in each of three metros. It searched plumbing and HVAC in
Seattle and Portland, Oregon, and plumbing in New York City. Of 30 listings,
29 had a phone with an identifiable Places data provider. Only two matched a
registry phone, both in Oregon. Those registrations did not confirm the
specific trade. No listing in that sample established a verified trade via
the passive registry match. This small sample motivated direct discovery
from active business licenses.

Prospector keeps the original provider where
[Overture field provenance](https://docs.overturemaps.org/schema/v1.18.0/reference/common/source_item/)
identifies it unambiguously. Provider attribution alone cannot establish
independent confirmation. Reusing an L&I record through passive matching
and direct discovery still contributes one source. A reported business
phone can be a personal mobile. It requires independent evidence before
being treated as corroborated.

## Local and specialist searches

On 2026-12-28 an isolated Rust harness called `overture::next_batch` with
`restaurant`, `book_publisher`, `tv_production` and `research_institute` together,
in that order. It passed each returned cursor back unchanged. The harness
checked that each release ID appeared at most once per search and that the
state matched. Outside named metros it also checked the exact normalized city.
Phoenix used the metro box. It was already in the earlier sample.

These **connector counts** show listings / listings with a website.
They precede company deduplication, site checks and sales qualification.
The publisher filter uses listing names to narrow the broader publisher
category. The studio category includes film. Neither establishes book
specialization, TV production, nor acceptance of unsolicited submissions.

| Geography | Pages | Restaurants | Publisher candidates | Studio candidates | Research institutes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Phoenix AZ | 8, exhausted | 8,875 / 7,046 | 13 / 11 | 18 / 14 | 79 / 64 |
| Portland ME | 5, exhausted | 401 / 315 | 1 / 1 | 1 / 1 | 5 / 4 |
| Durango CO | 11, exhausted | 164 / 124 | 0 / 0 | 0 / 0 | 1 / 1 |
| El Paso TX | 3, partial | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

An exhausted cursor means the connector finished the applicable row groups
in this edition. Coverage still depends on what was listed and classified.
`Durango CO` and `Durango, CO` produced identical sets of IDs on every page.
Both initially returned seven empty pages, then 42 listings on page eight.
Portland grew from three listings on the first page to 408 in total.
For cities without a metro box, the adapter starts near the state center
and filters each record by city. El Paso still had a continuation after just
12 of 173 groups in its first file. Its sample cannot estimate local supply.

## Coverage, limits and refreshes

* The [release manifest](../src-tauri/src/overture/files.rs) pins file names,
  lengths and bounding boxes from the seven STAC items overlapping US regions.
  Prospector reads selected columns from [public cloud objects](https://docs.overturemaps.org/getting-data/cloud-sources/)
  using byte ranges. It needs no credentials. A full national scan may transfer
  several gigabytes. The reader decodes optional phone and address fields
  but skips emails. A normalized street match uses a hash.
* Each page visits at most four row groups in one file, reusing the scan
  across approved categories. The reader limits transfers to six concurrent
  requests and 512 KiB per range. It caches the seven indexes and at most
  64 MiB of recently read compressed ranges in memory. Byte counts measure
  response bodies handled during successful batches, excluding cache hits.
* A checkpoint binds the release, category order, geography and position in
  each file. Completed files drop out of rotation. Empty pages can still have
  a continuation. A blocked page leaves its prior checkpoint intact.
* To change editions, inspect the replacement STAC collection and every item,
  update the version and matching assets together, verify provider licenses,
  schema and taxonomy, then rerun both commands. A search from another edition
  must start a new pass. Reusing its offsets would risk gaps and duplicates.

## Data credits

Prospector filters, normalizes and links [Overture Maps Places](https://docs.overturemaps.org/attribution/#places)
records with independent research. Discovery evidence preserves the release,
source record ID, dataset names and source license identifiers. Overture lists
Meta, Microsoft, PinMeTo, Krick, RenderSEO, DAC, BrightQuery, Birdeye, Uberall
and OpenTravel Alliance under [CDLA Permissive 2.0](https://cdla.dev/permissive-2-0/).
Foursquare OS Places data is copyright Foursquare Labs, Inc. and is distributed
under [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0) with the
[Foursquare notice](https://opensource.foursquare.com/places-notice-txt/).
Retain applicable licenses and notices when sharing derived data.

## Earlier regional sample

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

Further comparisons should apply the same 50-candidate cap and 75-second
site research budget on independent areas. Record new domains after
deduplication, failures, verified routes and reviewer-approved matches.
