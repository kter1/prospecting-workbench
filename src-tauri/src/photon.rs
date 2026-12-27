//! A second route to OpenStreetMap data, for when the Overpass mirrors fail.
//!
//! Measured from a home connection, about 86% of requests to the public
//! Overpass mirrors timed out or returned a gateway error, and some searches
//! got no answer from any of them. The data itself was never the problem. This
//! module reads the same records from different servers: Photon, a public
//! search service over OpenStreetMap, finds the businesses of a category
//! inside a bounded region, and the OpenStreetMap API returns their tags.
//!
//! It runs only after the map source has failed outright, and sends a handful
//! of requests per search, in keeping with both services' fair-use terms. The
//! tags come back in the same shape Overpass uses, so they go through the same
//! parser and the same injection and name checks.

use std::time::Duration;

use reqwest::Client;
use serde_json::Value;

use crate::{adapters, catalog, models::DiscoveryResult, regions};

const PHOTON: &str = "https://photon.komoot.io/api/";
const OSM_API: &str = "https://api.openstreetmap.org/api/0.6";
const REQUEST_SECONDS: u64 = 12;
/// Category-and-region lookups per search. Each costs one Photon request and
/// at most two OpenStreetMap API requests.
const MAX_LOOKUPS: usize = 4;
/// Photon's own ceiling on results per request.
const PHOTON_LIMIT: usize = 50;

/// `["craft"="hvac"]` as the key and value Photon filters on. Anything that
/// is not one plain equality is skipped rather than approximated.
fn tag_of(filter: &str) -> Option<(&str, &str)> {
    let inner = filter.strip_prefix("[\"")?.strip_suffix("\"]")?;
    let (key, value) = inner.split_once("\"=\"")?;
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "_:".contains(character))
    };
    (plain(key) && plain(value)).then_some((key, value))
}

/// Overpass writes a box as south,west,north,east; Photon wants
/// west,south,east,north.
fn photon_bbox(bbox: &str) -> Option<String> {
    let parts = bbox.split(',').map(str::trim).collect::<Vec<_>>();
    let [south, west, north, east] = parts.as_slice() else {
        return None;
    };
    parts
        .iter()
        .all(|part| part.parse::<f64>().is_ok())
        .then(|| format!("{west},{south},{east},{north}"))
}

/// Node and way ids named by a Photon answer.
fn element_ids(payload: &Value) -> (Vec<i64>, Vec<i64>) {
    let mut nodes = Vec::new();
    let mut ways = Vec::new();
    let features = payload
        .get("features")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for feature in features {
        let properties = &feature["properties"];
        let Some(id) = properties["osm_id"].as_i64().filter(|id| *id > 0) else {
            continue;
        };
        match properties["osm_type"].as_str() {
            Some("N") => nodes.push(id),
            Some("W") => ways.push(id),
            _ => {}
        }
    }
    (nodes, ways)
}

async fn get_json(
    client: &Client,
    url: reqwest::Url,
    source: &str,
    key: &str,
) -> Result<Value, String> {
    let response = client
        .get(url)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(REQUEST_SECONDS))
        .send()
        .await
        .map_err(|err| {
            format!(
                "{source} {}",
                if err.is_timeout() {
                    "timed out"
                } else {
                    "request failed"
                }
            )
        })?;
    if !response.status().is_success() {
        return Err(format!("{source} HTTP {}", response.status().as_u16()));
    }
    adapters::limited_json(response)
        .await
        .filter(|payload| payload[key].is_array())
        .ok_or_else(|| format!("{source} returned an unreadable or oversized response"))
}

/// Tags for a batch of nodes or ways, in Overpass's `elements` shape.
async fn tags(client: &Client, kind: &str, ids: &[i64]) -> Result<Value, String> {
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let url = reqwest::Url::parse_with_params(
        &format!("{OSM_API}/{kind}.json"),
        &[(kind, list.as_str())],
    )
    .map_err(|_| "OpenStreetMap API URL could not be built".to_string())?;
    get_json(client, url, "OpenStreetMap API", "elements").await
}

/// What the fallback found, and how many lookups it made.
pub struct PhotonOutcome {
    pub results: Vec<DiscoveryResult>,
    pub lookups: usize,
    pub failures: Vec<String>,
}

pub async fn discover(
    client: &Client,
    categories: &[String],
    geography: &str,
    limit: usize,
    rotation: usize,
) -> PhotonOutcome {
    let regions = regions::resolve(geography, rotation);
    let mut results = Vec::new();
    let mut lookups = 0;
    let mut failures = Vec::new();
    'search: for region in regions.iter() {
        let Some(bbox) = photon_bbox(region.bbox) else {
            continue;
        };
        for category in categories {
            for filter in catalog::filters(category).unwrap_or(&[]) {
                let Some((key, value)) = tag_of(filter) else {
                    continue;
                };
                if lookups == MAX_LOOKUPS || results.len() >= limit {
                    break 'search;
                }
                lookups += 1;
                let Ok(url) = reqwest::Url::parse_with_params(
                    PHOTON,
                    &[
                        ("q", category.replace('_', " ")),
                        ("osm_tag", format!("{key}:{value}")),
                        ("bbox", bbox.clone()),
                        ("limit", limit.clamp(5, PHOTON_LIMIT).to_string()),
                        ("lang", "en".into()),
                    ],
                ) else {
                    continue;
                };
                let found = match get_json(client, url, "Photon", "features").await {
                    Ok(found) => found,
                    Err(reason) => {
                        let throttled = reason.ends_with("HTTP 429");
                        failures.push(reason);
                        if throttled {
                            break 'search;
                        }
                        continue;
                    }
                };
                let (nodes, ways) = element_ids(&found);
                for (kind, ids) in [("nodes", nodes), ("ways", ways)] {
                    if ids.is_empty() {
                        continue;
                    }
                    match tags(client, kind, &ids).await {
                        Ok(payload) => results.extend(adapters::parse_overpass_elements(
                            &payload, category, region,
                        )),
                        Err(reason) => {
                            let throttled = reason.ends_with("HTTP 429");
                            failures.push(reason);
                            if throttled {
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
    }
    PhotonOutcome {
        results: adapters::dedupe_discoveries(results, limit),
        lookups,
        failures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_plain_equality_filter_becomes_a_photon_tag() {
        assert_eq!(tag_of("[\"craft\"=\"hvac\"]"), Some(("craft", "hvac")));
        assert_eq!(
            tag_of("[\"office\"=\"moving_company\"]"),
            Some(("office", "moving_company"))
        );
        assert_eq!(tag_of("[\"name\"~\"dent\"]"), None);
        assert_eq!(tag_of("[\"craft\"=\"hvac\"][\"website\"]"), None);
        assert_eq!(tag_of("[\"craft\"=\"a b\"]"), None);
    }

    #[test]
    fn every_curated_category_can_be_looked_up() {
        for category in catalog::CATEGORIES {
            for filter in category.filters {
                assert!(tag_of(filter).is_some(), "{}: {filter}", category.id);
            }
        }
    }

    #[test]
    fn the_bounding_box_is_reordered_for_photon() {
        assert_eq!(
            photon_bbox("39.45,-105.35,40.05,-104.55").as_deref(),
            Some("-105.35,39.45,-104.55,40.05")
        );
        assert_eq!(photon_bbox("1,2,3"), None);
        assert_eq!(photon_bbox("a,b,c,d"), None);
    }

    #[test]
    fn ids_are_read_from_a_photon_answer_and_bad_rows_are_skipped() {
        let payload = json!({ "features": [
            { "properties": { "osm_type": "N", "osm_id": 11 } },
            { "properties": { "osm_type": "W", "osm_id": 22 } },
            { "properties": { "osm_type": "R", "osm_id": 33 } },
            { "properties": { "osm_type": "N", "osm_id": -4 } },
            { "properties": { "osm_type": "N" } },
            "not an object"
        ]});
        assert_eq!(element_ids(&payload), (vec![11], vec![22]));
        assert_eq!(element_ids(&json!({})), (vec![], vec![]));
    }

    /// The OpenStreetMap API answers in the shape the Overpass parser reads,
    /// so the same name, injection and location rules apply.
    #[test]
    fn tags_from_the_openstreetmap_api_go_through_the_map_parser() {
        let payload = json!({ "version": "0.6", "elements": [
            { "type": "node", "id": 11, "lat": 39.7, "lon": -104.9, "tags": {
                "name": "Mile High Plumbing", "craft": "plumber",
                "website": "https://milehighplumbing.example", "addr:city": "Denver", "addr:state": "CO"
            }},
            { "type": "node", "id": 12, "tags": { "name": "." } }
        ]});
        let region = regions::resolve("Denver, CO", 0)[0];
        let parsed = adapters::parse_overpass_elements(&payload, "plumber", &region);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].company_name, "Mile High Plumbing");
        assert_eq!(
            parsed[0].location.as_deref(),
            Some("Denver, CO, United States")
        );
        assert_eq!(
            parsed[0].source_url,
            "https://www.openstreetmap.org/node/11"
        );
    }
}
