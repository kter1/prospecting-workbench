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

// Producer, public office area, official page to check.
const SITES: &[(&str, &str, &str)] = &[
    (
        "Zero Gravity Management",
        LA,
        "https://www.zerogravitymanagement.com/contact-us/",
    ),
    ("Night Drive Management", LA, "https://nightdrivela.com/"),
    (
        "Robb Entertainment",
        "United States",
        "https://robbent.com/submissions/",
    ),
    (
        "Shaky Alibi Productions",
        "Woodland Hills, California, United States",
        "https://www.shakyalibiproductions.com/pitch-us",
    ),
    (
        "Movikarma",
        "United States",
        "https://www.movikarma.org/pitch",
    ),
    (
        "Happy Misfit Productions",
        LA,
        "https://www.happy-misfit.com/contact",
    ),
    (
        "YASNY Entertainment",
        LA,
        "https://www.yasnyentertainment.com/pitch-us",
    ),
    (
        "Karga Seven Pictures",
        LA,
        "https://karga7la.com/pitch-your-idea",
    ),
    ("B6 Studios", LA, "https://www.b6studios.com/"),
];

pub fn lane() -> DiscoveryLane {
    DiscoveryLane {
        id: "producer-policies".into(),
        label: LABEL.into(),
        mode: "automatic".into(),
        source: SOURCE.into(),
        reason: "Check a small reviewed list of US production company websites for current TV query policies.".into(),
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
    SITES.iter().filter(|(_,location,_)| in_scope(&brief.geography, location))
        .filter_map(|&(company,location,site)| {
            let domain = db::normalize_domain(site)?;
            let identity = Text::new(&format!("{company} {domain} {location}"));
            if brief.exclusions.iter().any(|exclusion| !exclusion.trim().is_empty() && identity.mentions(exclusion)) {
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
                business_phone: None,
                reason: "Reviewed website to check for current producer instructions. Inclusion alone establishes no permission.".into(),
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
        assert_eq!(lanes, [SOURCE, "wikidata"]);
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
    }
}
