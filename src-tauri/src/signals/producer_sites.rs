//! First-party starting points independent of Wikidata. There is deliberately
//! no contact, eligibility, format or permission field. See docs/tv-discovery.md.

use crate::db;
use crate::matcher::{normalized, Text};
use crate::models::{DiscoveryLane, DiscoveryResult, SearchBrief};
use crate::regions;

pub(crate) const SOURCE: &str = "tv_policy_sites";
pub(crate) const LABEL: &str = "Producer policy pages";
const LIMIT: usize = 12;
const LA: &str = "Los Angeles, California, United States";
const NYC: &str = "New York City, New York, United States";

// Producer, public office areas, official page to check. A company with
// multiple offices still gets only one site check per run.
const SITES: &[(&str, &[&str], &str)] = &[
    (
        "Zero Gravity Management",
        &[LA, NYC],
        "https://www.zerogravitymanagement.com/contact-us/",
    ),
    ("Night Drive Management", &[LA], "https://nightdrivela.com/"),
    (
        "Auracle Productions",
        &["Malibu, California, United States"],
        "https://auracleproductions.com/",
    ),
    (
        "TCBL Productions",
        &["Miami Beach, Florida, United States"],
        "https://www.tcbrainlab.com/",
    ),
    (
        "SPACEMOB",
        &["Kansas, United States"],
        "https://space-mob.com/pitch-us/",
    ),
    (
        "Robb Entertainment",
        &["United States"],
        "https://robbent.com/submissions/",
    ),
    (
        "Shaky Alibi Productions",
        &["Woodland Hills, California, United States"],
        "https://www.shakyalibiproductions.com/pitch-us",
    ),
    (
        "Movikarma",
        &["United States"],
        "https://www.movikarma.org/pitch",
    ),
    (
        "Happy Misfit Productions",
        &[LA],
        "https://www.happy-misfit.com/contact",
    ),
    (
        "YASNY Entertainment",
        &[LA],
        "https://www.yasnyentertainment.com/pitch-us",
    ),
    (
        "Karga Seven Pictures",
        &[LA],
        "https://karga7la.com/pitch-your-idea",
    ),
    ("B6 Studios", &[LA], "https://www.b6studios.com/"),
];

pub fn lane() -> DiscoveryLane {
    DiscoveryLane {
        id: "producer-policies".into(),
        label: LABEL.into(),
        mode: "automatic".into(),
        source: SOURCE.into(),
        reason: format!("Check up to {} reviewed US producer websites for current TV query policies in the search area.", SITES.len().min(LIMIT)),
        limitation: "The list is selective. Each producer must still publish an open invitation and a usable query channel.".into(),
    }
}
fn in_scope(geography: &str, location: &str) -> bool {
    if matches!(
        normalized(geography).as_str(),
        "" | "united states"
            | "united states of america"
            | "u s"
            | "us"
            | "usa"
            | "u s a"
            | "nationwide"
            | "america"
    ) {
        return true;
    }
    let (Some(wanted), Some(found)) = (regions::place(geography), regions::place(location)) else {
        return false;
    };
    if wanted.state != found.state {
        return false;
    }
    if let Some(city) = regions::requested_city(geography) {
        return Text::new(location).mentions(&format!("\"{city}\""));
    }
    wanted.metro.is_none() || wanted.metro == found.metro
}

pub(crate) fn candidates(brief: &SearchBrief) -> Vec<DiscoveryResult> {
    if !super::is_tv_search(brief) || !super::is_tv_query(&brief.query) {
        return Vec::new();
    }
    SITES.iter()
        .filter_map(|&(company, offices, site)| {
            let location = offices.iter().copied().find(|place| in_scope(&brief.geography, place))?;
            let domain = db::normalize_domain(site)?;
            let identity = Text::new(&format!("{company} {domain} {location}"));
            if brief.exclusions.iter().any(|exclusion| {
                !exclusion.trim().is_empty() && identity.mentions(exclusion)
            }) {
                return None;
            }
            let url = db::normalize_public_url(site)?;
            Some(DiscoveryResult {
                source: LABEL.into(),
                company_name: company.into(),
                domain: Some(domain),
                website_url: Some(url.clone()),
                external_id: None,
                source_url: url,
                source_external_id: None,
                provenance: None,
business_phone: None,
                reason: format!("Reviewed producer site in {location}. Check its current TV query instructions before outreach."),
                location: Some(location.into()),
                identity_confidence: Some("medium".into()),
            })
        })
        .take(LIMIT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn policy_pages_are_bounded_public_candidates_only_for_the_approved_audience() {
        let mut brief = crate::local_model::interpret_search_brief(
            "Find television production companies that accept open queries for TV shows",
            None,
            "United States",
            10,
            None,
        )
        .await
        .unwrap();
        let lanes = brief
            .discovery_lanes
            .iter()
            .filter(|lane| lane.mode == "automatic")
            .map(|lane| lane.source.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            lanes,
            ["overture", SOURCE, "wikidata", "wikidata", "wikidata"]
        );
        let sources = brief
            .discovery_lanes
            .iter()
            .filter(|lane| lane.source == "wikidata")
            .map(|lane| lane.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(sources, ["tv-credits", "tv-memberships", "tv-production"]);
        let rows = candidates(&brief);
        assert!(!rows.is_empty() && rows.len() <= LIMIT);
        let mut domains = std::collections::HashSet::new();
        for row in &rows {
            assert_eq!(row.website_url.as_deref(), Some(row.source_url.as_str()));
            let url = url::Url::parse(&row.source_url).unwrap();
            assert!(url.scheme() == "https" && url.query().is_none() && url.fragment().is_none());
            assert!(row.business_phone.is_none());
            assert!(domains.insert(row.domain.as_deref().unwrap()));
        }
        brief.exclusions.push(rows[0].company_name.clone());
        assert!(candidates(&brief)
            .iter()
            .all(|row| row.source_url != rows[0].source_url));
        brief.geography = "Canada".into();
        assert!(candidates(&brief).is_empty());
        brief.geography = "United States".into();
        brief.query = "Payroll for TV production companies".into();
        assert!(candidates(&brief).is_empty());
    }

    #[test]
    fn broad_us_rows_do_not_satisfy_local_requests() {
        assert!(!in_scope("California", "United States"));
        assert!(!in_scope("Denver, CO", LA));
        assert!(in_scope("California", LA));
        assert!(in_scope("Los Angeles, CA", LA));
        assert!(!in_scope("San Francisco, CA", LA));
        assert!(!in_scope("Topeka, KS", "Kansas, United States"));
        assert!(!in_scope("Buffalo, NY", NYC));
    }

    #[tokio::test]
    async fn office_selection_precedes_geography_and_exclusion_checks() {
        let mut brief = crate::local_model::interpret_search_brief(
            "Find TV producers open to queries about a scripted television pilot",
            None,
            "United States",
            10,
            None,
        )
        .await
        .unwrap();
        let all = candidates(&brief);
        assert_eq!(
            all.len(),
            SITES.len(),
            "Every reviewed site must be reachable in a national search"
        );
        for (area, name, place) in [
            ("New York City, NY", "Zero Gravity Management", NYC),
            (
                "Miami, FL",
                "TCBL Productions",
                "Miami Beach, Florida, United States",
            ),
            ("Kansas", "SPACEMOB", "Kansas, United States"),
            (
                "Malibu, CA",
                "Auracle Productions",
                "Malibu, California, United States",
            ),
        ] {
            brief.geography = area.into();
            let rows = candidates(&brief);
            assert_eq!(rows.len(), 1, "{area}");
            assert_eq!(rows[0].company_name, name);
            assert_eq!(rows[0].location.as_deref(), Some(place));
            brief.exclusions.push(rows[0].domain.clone().unwrap());
            assert!(candidates(&brief).is_empty(), "{area}");
            brief.exclusions.pop();
        }
    }
}
