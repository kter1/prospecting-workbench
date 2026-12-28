//! Contact decisions are computed from current evidence, including on rechecks.
//! Only the trusted source adapters may emit verified_*_record claims. An
//! ordinary map, import, website or free-form excerpt is never a second vote.
use super::{current, db, official, place_site_matches};
use crate::models::{ContactPoint, Evidence, ProspectPackage};
use std::collections::HashSet;

fn field<'a>(row: &'a Evidence, key: &str) -> Option<&'a str> {
    let mut values = row
        .quality_flags
        .iter()
        .filter_map(|flag| flag.strip_prefix(key));
    let value = values.next()?.trim();
    (!value.is_empty()
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "unknown" | "unverified" | "none"
        )
        && values.next().is_none())
    .then_some(value)
}

fn claimed(row: &Evidence, package: &ProspectPackage) -> bool {
    matches!(
        row.source_kind.as_str(),
        "verified_phone_record" | "verified_fit_record"
    ) && row.account_id == package.account.id
        && current(row)
        && db::normalize_public_url(&row.source_url).is_some()
        && field(row, "origin=").is_some()
        && field(row, "operator=").is_some()
        && field(row, "location=").is_some()
        && !row.excerpt.trim().is_empty()
}

// A package is one location. Never combine evidence from two branches, even
// when their owner or switchboard is shared. Wait for a split or correction.
fn consistent_scope(package: &ProspectPackage, reference: &Evidence) -> bool {
    package
        .evidence
        .iter()
        .filter(|row| claimed(row, package))
        .all(|row| {
            field(row, "operator=") == field(reference, "operator=")
                && field(row, "location=") == field(reference, "location=")
        })
}

pub(super) fn matches_fit(package: &ProspectPackage, row: &Evidence, rule: &str) -> bool {
    row.source_kind == "verified_fit_record"
        && !rule.is_empty()
        && !rule.starts_with("tv_")
        && field(row, "rule=") == Some(rule)
        && claimed(row, package)
        && consistent_scope(package, row)
}

/// Expiration is checked again when the user opens or acts on a result.
pub(crate) fn verified_site(package: &ProspectPackage) -> bool {
    package.account.domain.is_some()
        && package.evidence.iter().any(|row| {
            matches!(
                row.source_kind.as_str(),
                "company_page" | "contact_page" | "leadership_page"
            ) && official(package, row)
        })
        && place_site_matches(package)
}

fn corroborated_phone(package: &ProspectPackage, value: &str) -> Vec<String> {
    let Some(number) = db::normalize_us_phone(value) else {
        return vec![];
    };
    let mut origins = HashSet::new();
    let mut publications = HashSet::new();
    let mut scope = None;
    let mut citations = Vec::new();
    for row in package
        .evidence
        .iter()
        .filter(|row| row.source_kind == "verified_phone_record" && claimed(row, package))
    {
        let location = (field(row, "operator="), field(row, "location="));
        if scope
            .replace(location)
            .is_some_and(|first| first != location)
        {
            return vec![];
        }
        if field(row, "phone=")
            .and_then(db::normalize_us_phone)
            .as_ref()
            != Some(&number)
        {
            // A current disagreement over the main line has to be researched.
            return vec![];
        }
        if let Some(origin) = field(row, "origin=") {
            origins.insert(origin.to_lowercase());
            publications.insert(db::normalize_public_url(&row.source_url));
            citations.push(row.id.clone());
        }
    }
    citations.sort_unstable();
    citations.dedup();
    if origins.len() >= 2 && publications.len() >= 2 && citations.len() >= 2 {
        citations
    } else {
        vec![]
    }
}

/// Return the actual supporting IDs. Empty means this route must be held.
/// The publication date is never inferred from the time the UI reads it.
pub(crate) fn contact_evidence_ids(
    package: &ProspectPackage,
    contact: &ContactPoint,
) -> Vec<String> {
    if contact.account_id != package.account.id || package.suppressed {
        return vec![];
    }
    let Some(domain) = &package.account.domain else {
        return if package.account.website_url.is_none()
            && contact.kind == "company_main"
            && contact.person_id.is_none()
        {
            corroborated_phone(package, &contact.value)
        } else {
            vec![]
        };
    };
    let valid = match contact.kind.as_str() {
        "company_main" | "work_direct" => db::normalize_us_phone(&contact.value).is_some(),
        "work_email" | "role_email" => db::normalize_email(&contact.value).is_some_and(|email| {
            email
                .split_once('@')
                .is_some_and(|(_, host)| host == domain || host.ends_with(&format!(".{domain}")))
        }),
        _ => false,
    };
    if !valid || !verified_site(package) {
        return vec![];
    }
    if contact.kind == "company_main" {
        let number = db::normalize_us_phone(&contact.value);
        let conflict = package.evidence.iter().any(|row| {
            row.source_kind == "verified_phone_record"
                && claimed(row, package)
                && field(row, "phone=").and_then(db::normalize_us_phone) != number
        });
        if conflict {
            return vec![];
        }
    }
    package
        .evidence
        .iter()
        .filter(|row| {
            row.id == contact.evidence_id
                && crate::research::contacts::allowed_purpose(&row.excerpt, &contact.value)
                && (!contact.kind.ends_with("email")
                    || (row
                        .excerpt
                        .to_ascii_lowercase()
                        .contains(&contact.value.to_ascii_lowercase())
                        && !matches!(row.source_kind.as_str(), "careers_page" | "company_news")))
                && (row.source_kind != "contact_record"
                    || contact.kind.ends_with("email")
                    || crate::research::contacts::scoped_line(
                        &package.account,
                        &row.excerpt,
                        &contact.value,
                    ))
                && matches!(
                    row.source_kind.as_str(),
                    "company_page"
                        | "contact_record"
                        | "contact_page"
                        | "leadership_page"
                        | "careers_page"
                        | "company_news"
                )
                && official(package, row)
        })
        .map(|row| row.id.clone())
        .collect()
}
