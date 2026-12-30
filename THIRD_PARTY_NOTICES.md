# Third-party notices

Prospecting Workbench depends on open-source Rust and JavaScript packages whose exact versions are locked in `src-tauri/Cargo.lock` and `pnpm-lock.yaml`.

Principal runtime components include Tauri, React, SQLite (bundled through rusqlite), reqwest, scraper, and their transitive dependencies. Local inference uses Ollama and the separately downloaded `qwen3.5:9b` model; their licenses remain their own. No paid prospecting data service or Apollo.io component is included.

Run `pnpm run generate:sbom` to generate the complete SPDX package inventory from both lockfiles before release. The generated artifact is the authoritative version-specific notice input.

Optional automatic local-business discovery uses OpenStreetMap data, which is made available under the Open Data Commons Open Database License (ODbL). Interfaces and exports containing OpenStreetMap-derived records must credit OpenStreetMap and its contributors and make the ODbL availability clear. See https://www.openstreetmap.org/copyright.

[Overture Maps Places](https://docs.overturemaps.org/attribution/#places) provides public listings processed by Prospector. The app selects categories and locations, standardizes names and URLs and links records across sources. Retain each record’s dataset attribution and license identifiers with derived exports. See the [source and license notes](docs/overture-evaluation.md) and [CDLA Permissive 2.0](https://cdla.dev/permissive-2-0/). Foursquare OS Places data is copyright Foursquare Labs, Inc. and distributed under [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0) with the [Foursquare notice](https://opensource.foursquare.com/places-notice-txt/).
