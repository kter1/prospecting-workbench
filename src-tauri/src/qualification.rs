use std::collections::HashSet;

use crate::matcher::{self, Text};
use crate::models::{
    CitedReason, FitAssessment, FitFeature, HardGate, ProspectPackage, SalesPlay, SearchBrief,
    TargetSegment,
};
use crate::regions;
use crate::{catalog, db, signals};
mod contacts;
mod purpose;
#[cfg(test)]
mod regressions;
#[cfg(test)]
mod replay;
mod size;
mod tv;
pub(crate) use contacts::{contact_evidence_ids, verified_site};
pub(crate) use size::requested_sizes;

/// Discovery records whose source query itself proved the organization type:
/// an OpenStreetMap element returned by a category filter, or a Wikidata item
/// returned as an instance of a resolved class.
const TYPE_SCOPED_RECORDS: &[&str] = &[
    "openstreetmap_record",
    "wikidata_record",
    "overture_places_record",
    "ror_record",
    "irs_record",
    "irs_eo_bmf_record",
];

#[derive(Debug, Clone)]
pub struct SearchQualification {
    pub assessment: FitAssessment,
    pub features: Vec<FitFeature>,
    pub state: String,
    pub evidence_confidence: String,
    pub rejection_reasons: Vec<String>,
}

pub(crate) fn current(item: &crate::models::Evidence) -> bool {
    let now = chrono::Utc::now();
    item.freshness == "fresh"
        && chrono::DateTime::parse_from_rfc3339(&item.retrieved_at)
            .is_ok_and(|when| when >= now - chrono::Duration::days(30) && when <= now)
        && item.quality_flags.iter().all(|flag| {
            if let Some(expiry) = flag.strip_prefix("expires=") {
                return chrono::DateTime::parse_from_rfc3339(expiry).is_ok_and(|date| date > now);
            }
            !matches!(
                flag.as_str(),
                "stale" | "contradictory" | "retired" | "retracted" | "conflict" | "expired"
            )
        })
}

pub(crate) fn official(package: &ProspectPackage, row: &crate::models::Evidence) -> bool {
    current(row)
        && row.account_id == package.account.id
        && package.account.domain.as_ref().is_some_and(|domain| {
            db::normalize_domain(&row.source_url).as_ref() == Some(domain)
                && db::normalize_public_url(&row.source_url).is_some()
        })
}

fn published_contact(package: &ProspectPackage, contact: &crate::models::ContactPoint) -> bool {
    !contact_evidence_ids(package, contact).is_empty()
}

pub fn has_business_contact(package: &ProspectPackage) -> bool {
    package
        .contacts
        .iter()
        .any(|contact| published_contact(package, contact))
}

/// Public directories can retain a previous owner's domain. Require a
/// corroborating name on the actual site before using its sales signals.
/// Generated discovery titles, keyword extracts and contacts cannot attest it.
fn place_site_matches(package: &ProspectPackage) -> bool {
    // A specialist source identifies its official host separately. In
    // particular a TV policy may be published on a page titled "Guidelines".
    if !package.evidence.iter().any(|item| {
        matches!(
            item.source_kind.as_str(),
            "overture_places_record" | "openstreetmap_record"
        )
    }) {
        return true;
    }
    if package.account.domain.is_none() {
        return true;
    }
    let name = matcher::normalized(&package.account.name);
    let pages = package
        .evidence
        .iter()
        .filter(|item| {
            matches!(
                item.source_kind.as_str(),
                "company_page" | "contact_page" | "leadership_page"
            ) && official(package, item)
        })
        .map(|item| {
            // A missing HTML title falls back to the host in the sanitizer.
            // That fallback cannot independently corroborate the business.
            if url::Url::parse(&item.source_url)
                .is_ok_and(|url| url.host_str() == Some(item.title.as_str()))
            {
                item.excerpt.clone()
            } else {
                format!("{} {}", item.title, item.excerpt)
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let pages = matcher::normalized(&pages);
    // A national suffix must not turn a brand word into a city token.
    let location = matcher::normalized(package.account.location.as_deref().unwrap_or(""));
    let location = location.strip_suffix(" united states").unwrap_or(&location);
    let area = location.split_whitespace().collect::<HashSet<_>>();
    let mut distinctive = HashSet::new();
    let mut local_only = false;
    for word in name.split_whitespace() {
        if area.contains(word) && word.len() >= 3 {
            local_only = true;
            continue;
        }
        if word.len() < 3
            || word.chars().all(|c| c.is_ascii_digit())
            || matches!(
                word,
                "the"
                    | "and"
                    | "inc"
                    | "corp"
                    | "llc"
                    | "ltd"
                    | "company"
                    | "services"
                    | "service"
                    | "solutions"
                    | "group"
                    | "restaurant"
                    | "agency"
                    | "partners"
                    | "institute"
                    | "research"
                    | "international"
                    | "heating"
                    | "conditioning"
                    | "cooling"
                    | "air"
                    | "hvac"
                    | "plumbing"
                    | "plumber"
                    | "plumbers"
                    | "drain"
                    | "sewer"
                    | "repair"
                    | "contractors"
                    | "home"
                    | "mechanical"
                    | "electric"
                    | "electrical"
            )
        {
            continue;
        }
        distinctive.insert(word);
    }
    // Short brands and names made up entirely of trade words need a full match.
    if distinctive.is_empty() {
        return !local_only
            && !name.is_empty()
            && format!(" {pages} ").contains(&format!(" {name} "));
    }
    let page_words = pages.split_whitespace().collect::<HashSet<_>>();
    page_words.intersection(&distinctive).count() >= distinctive.len().min(2)
}

// Different labels on the same underlying intake claim are not independent.
fn claim_key(rule: &str, quote: &str) -> String {
    let text = Text::new(quote);
    if intake_rule(rule) {
        if rule == "intake_hiring" {
            return "hiring".into();
        }
        if URGENT.is_match(quote) || text.mentions("urgent") || text.mentions("24/7") {
            return "emergency availability".into();
        }
        if SCHEDULING.is_match(quote) {
            return "scheduling".into();
        }
    }
    matcher::normalized(quote)
}

pub(crate) fn invitation_search(brief: &SearchBrief) -> bool {
    signals::is_tv_search(brief)
        || brief
            .positive_signals
            .iter()
            .any(|rule| rule.id == "accepting_submissions")
}

pub fn assess_for_search(package: &ProspectPackage, brief: &SearchBrief) -> SearchQualification {
    // Only currently supported evidence may affect a decision. In particular
    // an earlier, superseded excerpt must not hide a newer page or block a
    // match, and a policy older than a week needs to be rechecked.
    let tv = signals::is_tv_search(brief);
    let cutoff =
        chrono::Utc::now() - chrono::Duration::days(if invitation_search(brief) { 7 } else { 30 });
    let eligible = |row: &crate::models::Evidence| {
        row.account_id == package.account.id
            && current(row)
            && chrono::DateTime::parse_from_rfc3339(&row.retrieved_at)
                .is_ok_and(|seen| seen >= cutoff)
    };
    let mut filtered;
    let package = if package.evidence.iter().all(eligible) {
        package
    } else {
        filtered = package.clone();
        filtered.evidence.retain(eligible);
        &filtered
    };
    let texts = evidence_texts(package);
    let corpus = Text::new(
        &package
            .evidence
            .iter()
            .map(|item| {
                if has_synthetic_title(&item.source_kind) {
                    item.excerpt.clone()
                } else {
                    format!("{} {}", item.title, item.excerpt)
                }
            })
            .chain(std::iter::once(format!(
                "{} {} {}",
                package.account.name,
                package.account.location.as_deref().unwrap_or_default(),
                package.account.industry.as_deref().unwrap_or_default()
            )))
            .collect::<Vec<_>>()
            .join(" \n "),
    );

    let identity_ids = package
        .evidence
        .iter()
        .filter(|item| {
            (item.source_kind.contains("record")
                && !matches!(
                    item.source_kind.as_str(),
                    "contact_record" | "verified_fit_record"
                ))
                || item.source_kind == "company_page"
                || item.source_kind == "user_import"
        })
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    let site_issue = contacts::site_issue(package);
    let corroborated = place_site_matches(package) && site_issue.is_none();
    let identity_pass = corroborated && (verified_site(package) || !identity_ids.is_empty());
    let geography_pass = geography_matches(package, &brief.geography, &corpus);
    let recorded_elsewhere = recorded_in_another_state(package, &brief.geography);
    let excluded = brief
        .exclusions
        .iter()
        .find(|value| !value.trim().is_empty() && corpus.mentions(value));
    let mut hard_gates = vec![
        HardGate {
            label: "Stable public identity".into(),
            status: if identity_pass { "pass" } else { "unknown" }.into(),
            reason: if let Some(reason) = site_issue {
                reason.into()
            } else if !corroborated {
                "The listed website does not confirm the public business name. Verify the company before using its website evidence.".into()
            } else if identity_pass {
                "A company domain or attributable public business record anchors this identity."
                    .into()
            } else {
                "No stable company domain or authoritative business record was found.".into()
            },
        },
        HardGate {
            label: format!("Geography: {}", brief.geography),
            status: if geography_pass {
                "pass"
            } else if recorded_elsewhere.is_some() {
                "fail"
            } else {
                "unknown"
            }
            .into(),
            reason: if geography_pass {
                "The account location matches the approved search geography.".into()
            } else if let Some(state) = recorded_elsewhere {
                format!(
                    "The account is recorded in {state}, outside the approved geography ({}).",
                    brief.geography
                )
            } else {
                "The approved geography is not explicit in current public evidence.".into()
            },
        },
        HardGate {
            label: "Approved exclusions".into(),
            status: if excluded.is_some() { "fail" } else { "pass" }.into(),
            reason: excluded
                .map(|value| format!("Public evidence matched the exclusion: {value}."))
                .unwrap_or_else(|| "No approved exclusion was found in current evidence.".into()),
        },
    ];

    if tv {
        return tv::assess(package, brief, hard_gates);
    }

    let mut features = Vec::new();
    if invitation_search(brief) {
        purpose::literary_gate(package, brief, &mut hard_gates, &mut features);
    }
    for segment in brief.segments.iter().chain(&brief.related_segments) {
        let (label, evidence_ids) = if segment.id == catalog::GENERAL_BUSINESS
            && segment.label == catalog::GENERAL_BUSINESS_LABEL
        {
            // "General private businesses" names no type a page could state.
            // Only a discovery source that searched by type can establish it.
            (
                "Organization type established by the discovery source".to_string(),
                package
                    .evidence
                    .iter()
                    .filter(|item| TYPE_SCOPED_RECORDS.contains(&item.source_kind.as_str()))
                    .map(|item| item.id.clone())
                    .collect::<Vec<_>>(),
            )
        } else {
            let needles = segment_needles(segment);
            (
                segment.label.clone(),
                package
                    .evidence
                    .iter()
                    .zip(&texts)
                    .filter(|(item, text)| {
                        if segment.id == catalog::GENERAL_BUSINESS
                            && item.source_kind == "overture_places_record"
                        {
                            return false;
                        }
                        needles.iter().any(|needle| text.mentions(needle))
                    })
                    .map(|(item, _)| item.id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        if !evidence_ids.is_empty() {
            features.push(FitFeature {
                rule_id: format!("segment:{}", segment.id),
                label,
                component: "icp".into(),
                value: "present".into(),
                points_awarded: if features.iter().any(|f| f.component == "icp") {
                    0
                } else {
                    70
                },
                evidence_ids,
                confidence: "high".into(),
            });
        }
    }
    if geography_pass {
        features.push(FitFeature {
            rule_id: "geography".into(),
            label: format!("Located in {}", brief.geography),
            component: "icp".into(),
            value: "present".into(),
            points_awarded: 20,
            evidence_ids: identity_ids.clone(),
            confidence: "medium".into(),
        });
    }
    size::assess(package, brief, &mut hard_gates, &mut features);
    let invited_email = features
        .iter()
        .any(|f| f.rule_id == "literary_route" && f.component == "policy");
    let has_route = has_business_contact(package) || invited_email;
    hard_gates.push(HardGate {
        label: "Published business contact".into(),
        status: if has_route { "pass" } else { "unknown" }.into(),
        reason: if has_route {
            "A published email address or business phone is backed by current evidence."
        } else if package.account.domain.is_none() && package.account.website_url.is_none() {
            "Two independent current sources must agree on the same business phone, operator and location."
        } else {
            "No current business email or phone was confirmed on the company website."
        }
        .into(),
    });
    // One sentence is one piece of evidence. Keyed on the excerpt text rather
    // than the row id, because the same line can be stored under two rows.
    let mut awarded_excerpts = HashSet::new();
    let mut awarded_keywords = HashSet::new();
    let mut awarded_claims = HashSet::new();
    for rule in &brief.positive_signals {
        let matched = signal_matches(package, &texts, &rule.id, &rule.keywords);
        let mut available = matched
            .into_iter()
            // Keep the full citation at extraction. A booking prompt or
            // emergency phone line cannot earn a second score for intake.
            .filter(|(_, quote)| {
                rule.id != "call_first"
                    || (!URGENT.is_match(quote)
                        && !SCHEDULING.is_match(quote)
                        && !RAPID_RESPONSE.is_match(quote))
            })
            .filter(|(_, quote)| !awarded_excerpts.contains(&matcher::normalized(quote)))
            .filter(|(_, quote)| !awarded_claims.contains(&claim_key(&rule.id, quote)))
            .collect::<Vec<_>>();
        available.sort_by_key(|(item, _)| {
            !(item.source_kind == "rule_excerpt" && item.title == rule.label)
        });
        // Repeating a rule under a different label does not create an
        // independent signal even when the same keyword appears twice.
        let mut keywords = rule
            .keywords
            .iter()
            .map(|k| matcher::normalized(k))
            .collect::<Vec<_>>();
        keywords.sort();
        keywords.dedup();
        if awarded_keywords.contains(&keywords) {
            available.clear();
        }
        if available.is_empty() && rule.hard_gate {
            hard_gates.push(HardGate {
                label: format!("Required signal: {}", rule.label),
                // Absent evidence is not counter-evidence, so this is unknown
                // rather than a failure: the candidate stays reviewable.
                status: "unknown".into(),
                reason: format!(
                    "Required signal not found in public evidence: {}.",
                    rule.label
                ),
            });
        }
        // The rule consumes one sentence, preferring the line the crawler
        // extracted for this very rule. Consuming every matching sentence
        // starved later rules: a line that mentions "literary department"
        // and "submissions" must still be available to the submissions rule.
        if let Some((first, quote)) = available.first() {
            awarded_excerpts.insert(matcher::normalized(quote));
            awarded_claims.insert(claim_key(&rule.id, quote));
            awarded_keywords.insert(keywords);
            features.push(FitFeature {
                rule_id: rule.id.clone(),
                label: rule.label.clone(),
                component: rule.component.clone(),
                value: "present".into(),
                points_awarded: rule.points.clamp(0, 100),
                evidence_ids: vec![first.id.clone()],
                confidence: "high".into(),
            });
        }
    }

    if brief.positive_signals.iter().any(|r| intake_rule(&r.id)) {
        static EXISTING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?i)\b(?:our (?:existing |current )?(?:answering service|call cent(?:er|re)|virtual receptionist)|we (?:have|use) (?:an? )?(?:answering service|call cent(?:er|re)|virtual receptionist))\b").unwrap()
        });
        if let Some(row) = package
            .evidence
            .iter()
            .find(|row| official(package, row) && EXISTING.is_match(&row.excerpt))
        {
            features.push(FitFeature{rule_id:"existing_intake".into(),label:"An existing answering service may already cover calls. Which requests, if any, still need coverage?".into(),component:"context".into(),value:"contrary".into(),points_awarded:0,evidence_ids:vec![row.id.clone()],confidence:"medium".into()});
        }
    }
    let icp_fit = features
        .iter()
        .filter(|item| item.component == "icp")
        .map(|item| item.points_awarded)
        .sum::<i64>()
        .clamp(0, 100);
    let signal_relevance = features
        .iter()
        .filter(|item| item.component == "signal")
        .map(|item| item.points_awarded)
        .sum::<i64>()
        .clamp(0, 100);
    let persona_fit = persona_score(package, &brief.target_personas);
    let evidence_contactability = evidence_score(package, identity_pass, invited_email);
    let signals = features
        .iter()
        .filter(|feature| {
            feature.component == "signal"
                && feature.points_awarded > 0
                && !feature.evidence_ids.is_empty()
        })
        .map(|feature| feature.rule_id.as_str())
        .collect::<HashSet<_>>()
        .len();
    hard_gates.push(HardGate {
        label: "Two independent signals".into(),
        status: if signals >= 2 { "pass" } else { "unknown" }.into(),
        reason: format!("Found {signals} distinct product signals with separate supporting quotes. At least two are required."),
    });
    let failed = hard_gates.iter().any(|gate| gate.status == "fail");
    let unknown = hard_gates.iter().any(|gate| gate.status == "unknown");
    let total = if failed {
        0
    } else {
        weighted(
            icp_fit,
            signal_relevance,
            persona_fit,
            evidence_contactability,
        )
    };
    let direct_signal = signals > 0;
    let evidence_confidence = evidence_confidence(package, identity_pass);
    let mut rejection_reasons = Vec::new();
    if failed {
        rejection_reasons.extend(
            hard_gates
                .iter()
                .filter(|gate| gate.status == "fail")
                .map(|gate| gate.reason.clone()),
        );
    }
    rejection_reasons.extend(
        hard_gates
            .iter()
            .filter(|gate| gate.status == "unknown" && gate.label.starts_with("Required signal"))
            .map(|gate| gate.reason.clone()),
    );
    // An unconfirmed identity or location also keeps a candidate out of the
    // strong matches, and used to do so without saying anything.
    rejection_reasons.extend(
        hard_gates
            .iter()
            .filter(|gate| gate.status == "unknown" && !gate.label.starts_with("Required signal"))
            .map(|gate| gate.reason.clone()),
    );
    if !direct_signal {
        rejection_reasons
            .push("No direct public evidence matched an approved product-relevant signal.".into());
    }
    if total < brief.qualification_threshold {
        rejection_reasons.push(format!(
            "Deterministic fit score {total} is below the approved threshold {}.",
            brief.qualification_threshold
        ));
    }
    let state = if failed || (!direct_signal && total < brief.qualification_threshold - 20) {
        "rejected"
    } else if !unknown && direct_signal && total >= brief.qualification_threshold {
        "qualified"
    } else {
        "needs_review"
    }
    .to_string();
    if state != "qualified" {
        features.retain(|f| f.rule_id != "literary_route");
        if let Some(gate) = hard_gates
            .iter_mut()
            .find(|g| g.label == "Literary query permission" && g.status == "pass")
        {
            gate.reason = "Hold the route until eligibility is rechecked.".into();
        }
    }
    let reasons = features
        .iter()
        .filter(|feature| !feature.evidence_ids.is_empty())
        .map(|feature| CitedReason {
            text: feature.label.clone(),
            evidence_ids: feature.evidence_ids.clone(),
        })
        .collect();
    SearchQualification {
        assessment: FitAssessment {
            hard_gates,
            icp_fit,
            signal_relevance,
            persona_fit,
            evidence_contactability,
            total,
            reasons,
        },
        features,
        state,
        evidence_confidence,
        rejection_reasons,
    }
}

pub fn assess_for_play(package: &ProspectPackage, play: &SalesPlay) -> FitAssessment {
    let corpus = Text::new(
        &package
            .evidence
            .iter()
            .map(|item| format!("{} {}", item.title, item.excerpt))
            .collect::<Vec<_>>()
            .join(" \n "),
    );
    let industry_match = play
        .icp_industries
        .iter()
        .any(|industry| !industry.trim().is_empty() && corpus.mentions(industry));
    let excluded = play
        .exclusions
        .iter()
        .find(|exclusion| !exclusion.trim().is_empty() && corpus.mentions(exclusion));
    let hard_gates = vec![HardGate {
        label: "Approved exclusions".into(),
        status: if excluded.is_some() { "fail" } else { "pass" }.into(),
        reason: excluded
            .map(|value| format!("Evidence matched the exclusion: {value}."))
            .unwrap_or_else(|| "No approved exclusion was found in current evidence.".into()),
    }];
    let icp_fit = if play.icp_industries.is_empty() {
        50
    } else if industry_match {
        85
    } else {
        25
    };
    let signal_relevance = (package.signals.len() as i64 * 25).clamp(0, 100);
    let persona_fit = persona_score(package, &play.target_personas);
    let evidence_contactability = evidence_score(package, package.account.domain.is_some(), false);
    let failed = hard_gates.iter().any(|gate| gate.status == "fail");
    FitAssessment {
        hard_gates,
        icp_fit,
        signal_relevance,
        persona_fit,
        evidence_contactability,
        total: if failed {
            0
        } else {
            weighted(
                icp_fit,
                signal_relevance,
                persona_fit,
                evidence_contactability,
            )
        },
        reasons: package
            .evidence
            .iter()
            .take(3)
            .map(|item| CitedReason {
                text: format!("Public evidence: {}", item.title),
                evidence_ids: vec![item.id.clone()],
            })
            .collect(),
    }
}

/// Evidence rows that quote a whole crawled page's opening text.
const PAGE_LEVEL_KINDS: &[&str] = &[
    "company_page",
    "contact_page",
    "careers_page",
    "company_news",
    "leadership_page",
];

/// Rows that quote one line chosen for a rule.
fn is_line_level(source_kind: &str) -> bool {
    source_kind == "rule_excerpt" || source_kind.starts_with("workflow_")
}

/// Evidence kinds whose title the application wrote rather than the page.
///
/// Matching those titles let a fact satisfy its own rule: an excerpt titled
/// "After-hours service evidence" matched "after hours" even when the quoted
/// line said "we do not offer emergency service".
fn has_synthetic_title(source_kind: &str) -> bool {
    ["workflow_", "rule_", "persona_", "technology_", "verified_"]
        .iter()
        .any(|prefix| source_kind.starts_with(prefix))
}

/// The published text of each evidence row, in order.
fn evidence_texts(package: &ProspectPackage) -> Vec<Text> {
    package
        .evidence
        .iter()
        .map(|item| {
            if has_synthetic_title(&item.source_kind) {
                Text::new(&item.excerpt)
            } else {
                Text::new(&format!("{} {}", item.title, item.excerpt))
            }
        })
        .collect()
}

/// Phrases that establish a segment: its catalog id, curated synonyms, and its
/// full label as one phrase. Never single words split out of the label, which
/// is how "Law firms" used to match any page saying "firms".
fn segment_needles(segment: &TargetSegment) -> Vec<String> {
    let mut needles = vec![segment.label.clone()];
    if segment.id == signals::TV_SEGMENT {
        needles.extend(
            [
                "TV production company",
                "television production company",
                "TV studio",
                "television studio",
            ]
            .map(str::to_owned),
        );
    }
    if let Some(category) = segment
        .discovery_category
        .as_deref()
        .and_then(catalog::find)
        .or_else(|| catalog::find(&segment.id))
    {
        needles.push(category.id.replace('_', " "));
        needles.extend(category.synonyms.iter().map(|value| value.to_string()));
    }
    needles
}

/// Evidence that affirms any of `keywords`, from sources trusted for signals.
fn signal_matches<'a>(
    package: &'a ProspectPackage,
    texts: &[Text],
    rule_id: &str,
    keywords: &[String],
) -> Vec<(&'a crate::models::Evidence, &'a str)> {
    let needles = keywords
        .iter()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| value.len() >= 3)
        .collect::<Vec<_>>();
    // A page yields one row for the page and one per line that supports a
    // rule. Crediting both would let one sentence count twice, once inside the
    // page excerpt and once on its own, so a page row is only eligible for a
    // page that produced no line-level evidence (older research, or a page
    // whose title alone carries the signal).
    let line_level_pages = package
        .evidence
        .iter()
        .filter(|item| is_line_level(&item.source_kind))
        .map(|item| item.source_url.as_str())
        .collect::<HashSet<_>>();
    package
        .evidence
        .iter()
        .zip(texts)
        .filter_map(|(item, text)| {
            let trusted_kind = !item.source_kind.ends_with("_record")
                && !matches!(
                    item.source_kind.as_str(),
                    "tv_policy" | "tv_form" | "size_excerpt"
                )
                && item.source_kind != "user_import"
                && item.source_kind != "persona_excerpt"
                && (!PAGE_LEVEL_KINDS.contains(&item.source_kind.as_str())
                    || !line_level_pages.contains(item.source_url.as_str()));
            // Only a contradiction disqualifies evidence from scoring. The
            // `incomplete` flag fires on any excerpt under 48 characters, which
            // silently discarded short but perfectly valid workflow evidence
            // such as "24/7 emergency service".
            // A title and a body excerpt are separate statements. Combining
            // "Emergency plumbing" and "Same day service" fabricated a match.
            let quote;
            let text = if has_synthetic_title(&item.source_kind) {
                text
            } else {
                quote = Text::new(&item.excerpt);
                &quote
            };
            if !(trusted_kind && official(package, item))
                && !contacts::matches_fit(package, item, rule_id)
            {
                return None;
            }
            if intake_rule(rule_id)
                && rule_id != "intake_hiring"
                && (item.source_kind == "careers_page"
                    || NON_CUSTOMER_PAGE.is_match(&item.source_url))
            {
                return None;
            }
            supporting_statement(rule_id, &needles, &item.excerpt, text).map(|quote| (item, quote))
        })
        .collect()
}

#[cfg(test)]
fn matching_signal_evidence_ids(package: &ProspectPackage, keywords: &[String]) -> Vec<String> {
    signal_matches(package, &evidence_texts(package), "", keywords)
        .into_iter()
        .map(|(item, _)| item.id.clone())
        .collect()
}

pub(crate) fn intake_rule(id: &str) -> bool {
    matches!(
        id,
        "after_hours" | "call_first" | "appointment" | "intake_hiring"
    )
}

/// Keep a quote inside a sentence. Splitting only at whitespace after
/// punctuation preserves domains, decimals and phone numbers in the source.
pub(crate) fn statements(mut line: &str) -> impl Iterator<Item = &str> {
    static END: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[.!?]\s+").unwrap());
    std::iter::from_fn(move || {
        if line.is_empty() {
            return None;
        }
        let end = END.find(line).map_or(line.len(), |m| m.end());
        let (statement, rest) = line.split_at(end);
        line = rest;
        Some(statement.trim())
    })
}

// A response-time promise is not a second, independent way to book.
static RAPID_RESPONSE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b(?:(?:immediate|quick|rapid|fast|urgent) (?:service|repair|response|assistance|help|dispatch)|no matter (?:what|the) time|any time of (?:the )?day)\b").unwrap()
});
static NON_CUSTOMER_PAGE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)/(?:careers?|employment|job-application|join-our-team|testimonials?|customer-reviews?)(?:[/?#.]|$)").unwrap()
});

static SCHEDULING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)\b(?:schedul(?:e|ing)|appoint(?:ment|ments)|book(?:ing)?|consultations?|reserve|select (?:a |your )?(?:date|time))\b"
    ).unwrap()
});
static URGENT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)\b(?:24[ /-]7|24[ -]hours?|after[ -]hours|emergency|at night|around the clock)\b",
    )
    .unwrap()
});

/// Apply the same checks to newly fetched text and historical excerpts.
/// An FAQ question, customer anecdote or prevention tip does not establish
/// the business's service hours, intake channel or scheduling process.
pub(crate) fn supporting_statement<'a>(
    id: &str,
    keywords: &[String],
    line: &'a str,
    text: &Text,
) -> Option<&'a str> {
    let matches = |text: &Text| {
        keywords
            .iter()
            .any(|keyword| matches_keyword(text, keyword))
    };
    if !intake_rule(id) {
        return matches(text).then_some(line);
    }
    static ANECDOTE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:(?:i|we) (?:called|booked|scheduled|had|needed|recommend)|shout[ -]out to|my (?:call|appointment|mom|dad|husband|wife)|they (?:scheduled|booked|called|kept|show|showed|came|arrived)|scheduled (?:an|the) appointment for (?:me|us|the next day))\b").unwrap()
    });
    static PERSONAL_OR_RECRUITING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(
        || {
            regex::Regex::new(r"(?i)\b(?:i (?:was|knew|felt|found|wasn't)|my (?:ac|hvac|furnace|plumbing|system|unit|home)|thank(?:s| you)[^.!?]{0,32} for (?:your |the |such )?(?:after[ -]hours|emergency|great|excellent|fast|quick)|equal opportunity employer|employment application|apply for (?:this|a) (?:job|position)|upload (?:a |your )?(?:resume|cv))\b").unwrap()
        },
    );
    static PREVENTION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:avoid|prevent|reduce|reducing|preventing|avoiding|minimize|fewer)\b(?:\s+\w+){0,5}\s+emergency\b").unwrap()
    });
    static RESPONSE_WINDOW: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:(?:within|in|allow|up to|at least|before|less than)\s+(?:\w+\s+){0,2}24[ -]hours?|24[ -]hours?(?:['’])?\s+(?:advance |prior )?(?:notice|response|cancellations?|before|in advance))\b").unwrap()
    });
    static GENERIC_CALL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:please )?(?:give us a call|call(?: us)?)(?: now| today)?(?: and(?: enjoy\b.*)?)?[\s:!.\d()+-]*$",
        )
        .unwrap()
    });
    static NON_SERVICE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)\b(?:opt[ -]?out|unsubscribe|marketing consent|technical storage|privacy policy|cookies?|legitimate purpose|utility company|local utility|gas company|call 911|following day|next business day|for additional questions)\b"
    ).unwrap()
    });
    static SERVICE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)\b(?:emergenc(?:y|ies)|dispatch\w*|repairs?|plumb\w*|technicians?|dental|veterinary|assistance|service[s]?|support|answer\w*|respond\w*|on[ -]call|hotline|delivery|urgent care|contractors?|heating|cooling|maintenance|response|appointments?|estimates?|consultations?|book|scheduling)\b"
    ).unwrap()
    });
    static UNSUPPORTED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:highest priority|you should|tips (?:for|to)|what to do|how to|frequently asked questions|(?:he|she) (?:called|scheduled|booked|arrived|answered)|after i |when i |they beat|couldn.t be happier|five stars|review by|customer testimonial|the technician was|to fill out (?:the )?application|salary requirements|you(?: are|.re) working with)\b").unwrap()
    });
    static HIRING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:hiring|vacancy|position open|job opening|join our team|we(?: are|.re) (?:looking|seeking)|now accepting applications)\b").unwrap()
    });
    let operational = |s: &str| {
        if NON_SERVICE.is_match(s)
            || UNSUPPORTED.is_match(s)
            || (id != "intake_hiring" && PERSONAL_OR_RECRUITING.is_match(s))
        {
            return false;
        }
        match id {
            "after_hours" => SERVICE.is_match(s),
            "call_first" => SERVICE.is_match(s),
            "appointment" => {
                SCHEDULING.is_match(s)
                    && !URGENT.is_match(s)
                    && s.split_whitespace().count() >= 3
                    && !(s.to_ascii_lowercase().starts_with("to ")
                        && s.split_whitespace().count() <= 5)
            }
            "intake_hiring" => HIRING.is_match(s) && !s.to_lowercase().contains("fee"),
            _ => true,
        }
    };
    // A previous version stored entire paragraphs. Never join words
    // across sentence boundaries to recover a missing signal on re-score.
    statements(line).find(|&sentence| {
        if sentence.ends_with('?') {
            return false;
        }
        let part;
        let candidate = if sentence == line {
            text
        } else {
            part = Text::new(sentence);
            &part
        };
        matches(candidate)
            && operational(sentence)
            && !ANECDOTE.is_match(sentence)
            && (id != "call_first" || !GENERIC_CALL.is_match(sentence))
            && (id != "after_hours"
                || !(PREVENTION.is_match(sentence) || RESPONSE_WINDOW.is_match(sentence)))
    })
}

/// Keyword variants that mean the same thing in ordinary business copy.
///
/// The matcher already handles plurals, verb forms and a few words in between;
/// this table covers genuine synonyms. A site saying "open 24 hours a day" or
/// "call today to book" otherwise matches nothing, scores zero signal relevance and
/// cannot qualify.
fn keyword_variants(needle: &str) -> Vec<String> {
    let mut variants = vec![needle.to_string()];
    let extra: &[&str] = match needle {
        "24 7" | "24/7" | "24 hour" => &[
            "24 hours",
            "24 hour",
            "24 7",
            "around the clock",
            "open 24 hours",
            "always open",
        ],
        "after hours" => &["after hours", "evening service", "nights and weekends"],
        "emergency service" => &[
            "emergency service",
            "emergency services",
            "emergency repair",
            "emergency calls welcome",
            "available for emergency calls",
        ],
        "call now" | "call us" => &[
            "call now",
            "call us",
            "call today to book",
            "call today to schedule",
            "call today for service",
            "give us a call",
            "call our office",
        ],
        "phone consultation" | "speak with" => &[
            "phone consultation",
            "speak with",
            "talk to a",
            "free phone consultation",
        ],
        "schedule an appointment" | "appointment" => &[
            "schedule an appointment",
            "book an appointment",
            "request an appointment",
            "make an appointment",
            "book appointment",
            "schedule appointment",
            "\"appointments available\"",
            "\"weekend appointments\"",
            "\"book online\"",
            "\"schedule service\"",
            "\"schedule a visit\"",
        ],
        "request service" => &["request service", "service request", "request a quote"],
        "dispatcher" => &["dispatcher", "dispatchers", "dispatch"],
        "receptionist" => &["receptionist", "receptionists", "front desk"],
        "intake specialist" => &["intake specialist", "intake coordinator", "client intake"],
        "customer service representative" => &[
            "customer service representative",
            "customer service rep",
            "call center",
        ],
        "we are hiring" | "hiring" => &["we are hiring", "we re hiring", "now hiring"],
        "open positions" | "job openings" => {
            &["open positions", "job openings", "current openings"]
        }
        // Quoted: "location" in the singular is evidence of one premise, so
        // these must not be stemmed into each other.
        "locations" | "\"locations\"" | "service areas" | "areas we serve" => &[
            "\"locations\"",
            "service areas",
            "areas we serve",
            "\"multiple locations\"",
        ],
        "new location" => &["new location", "newly opened", "now open in"],
        "launched" | "introducing" => &["launched", "introducing", "we launched", "announcing"],
        _ => &[],
    };
    variants.extend(extra.iter().map(|value| value.to_string()));
    variants.sort();
    variants.dedup();
    variants
}

pub(crate) fn matches_keyword(text: &Text, needle: &str) -> bool {
    // A cookie banner naming "GDPR" is the website's furniture, not a
    // statement about the business.
    if text.is_consent_banner() {
        return false;
    }
    let affirms = |phrase: &str| {
        keyword_variants(phrase)
            .iter()
            .any(|variant| text.affirms(variant))
    };
    // "hiring <role>" means the line is about hiring and names the role, in
    // either order and however far apart. Matching the role alone credited a
    // staff biography ("Office Manager Patty brings over 20 years...") as
    // hiring; requiring the two words side by side missed "we are hiring a
    // dental assistant and a front office coordinator".
    if let Some(role) = needle.strip_prefix("hiring ") {
        return HIRING_CONTEXT.iter().any(|word| text.affirms(word)) && affirms(role);
    }
    affirms(needle)
}

/// Words that make a line about recruiting rather than about current staff.
const HIRING_CONTEXT: &[&str] = &[
    "hiring",
    "job openings",
    "open positions",
    "position",
    "opening",
    "apply",
    "careers",
    "join our team",
    "wanted",
];

/// Whether the account is inside the approved geography.
///
/// A recorded location is the strongest provenance, so when it can be placed it
/// decides: a dentist recorded in New Jersey is not in Pennsylvania however
/// often its pages mention Philadelphia. Only an account with no placeable
/// location falls back to the evidence naming the place.
fn geography_matches(package: &ProspectPackage, geography: &str, corpus: &Text) -> bool {
    let requested = geography.trim();
    let location = package.account.location.as_deref();
    let Some(wanted) = regions::place(requested) else {
        let normalized = matcher::normalized(requested);
        let nationwide = normalized.is_empty()
            || ["united states", "usa", "us", "u s", "nationwide", "america"]
                .iter()
                .any(|value| Text::new(&normalized).mentions(value));
        return if nationwide {
            location.is_some()
                || ["united states", "usa", "u s"]
                    .iter()
                    .any(|value| corpus.mentions(value))
        } else {
            location.is_some_and(|value| Text::new(value).mentions(requested))
                || corpus.mentions(requested)
        };
    };
    if let Some(found) = location.and_then(regions::place) {
        if let Some(city) = regions::requested_city(requested) {
            return found.state == wanted.state
                && location.is_some_and(|value| Text::new(value).mentions(&format!("\"{city}\"")));
        }
        return match (wanted.metro, found.metro) {
            (Some(metro), Some(found_metro)) => found_metro == metro,
            // A suburb the metro table does not name (Gilbert, AZ in a Phoenix
            // search) is placed by its state alone. The state agreeing is as
            // much as its address can say; a different state is a mismatch.
            _ => found.state == wanted.state,
        };
    }
    if let Some(city) = regions::requested_city(requested) {
        return corpus.mentions(&format!("\"{city}\"")) && corpus.mentions(wanted.state);
    }
    match wanted.metro {
        Some(metro) => corpus.mentions(metro.trim_end_matches(" metro")),
        None => corpus.mentions(wanted.state),
    }
}

/// The state an account is recorded in, when that is known and is not the
/// state the search asked for.
///
/// A location that cannot be placed, or a search that names no state, gives
/// `None`: only a known mismatch is a reason to exclude. Without this, a
/// reference-data lane that fell back to the whole country put restaurants
/// from New York and Los Angeles among the near matches for an Austin search.
fn recorded_in_another_state(package: &ProspectPackage, geography: &str) -> Option<&'static str> {
    let wanted = regions::place(geography.trim())?;
    let found = regions::place(package.account.location.as_deref()?)?;
    (found.state != wanted.state).then_some(found.state)
}

fn persona_score(package: &ProspectPackage, personas: &[String]) -> i64 {
    let personas = personas
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    if personas.is_empty() {
        return 0;
    }
    if package.people.iter().any(|person| {
        person
            .title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .is_some_and(|title| {
                let title = Text::new(title);
                personas.iter().any(|persona| title.mentions(persona))
            })
    }) {
        100
    } else if package
        .evidence
        .iter()
        // Only pages that introduce people. Any excerpt used to count, so a
        // company named "... Partners" matched the persona "Partner".
        .filter(|item| {
            matches!(
                item.source_kind.as_str(),
                "persona_excerpt" | "leadership_page"
            )
        })
        .any(|item| {
            let excerpt = Text::new(&item.excerpt);
            personas.iter().any(|persona| excerpt.mentions(persona))
        })
    {
        65
    } else {
        0
    }
}

fn evidence_score(package: &ProspectPackage, identity_pass: bool, invited_email: bool) -> i64 {
    let identity = if identity_pass { 35 } else { 0 };
    let evidence = (package.evidence.len() as i64 * 12).clamp(0, 25);
    let contact = if invited_email
        || package
            .contacts
            .iter()
            .any(|item| item.kind.contains("email") && published_contact(package, item))
    {
        40
    } else if package
        .contacts
        .iter()
        .any(|item| !item.kind.contains("email") && published_contact(package, item))
    {
        25
    } else {
        0
    };
    (identity + evidence + contact).clamp(0, 100)
}

fn evidence_confidence(package: &ProspectPackage, identity_pass: bool) -> String {
    let publishers = package
        .evidence
        .iter()
        .filter_map(|item| url::Url::parse(&item.source_url).ok())
        .filter_map(|url| url.host_str().map(str::to_owned))
        .collect::<HashSet<_>>();
    if identity_pass
        && package.evidence.len() >= 2
        && publishers.len() >= 2
        && package
            .evidence
            .iter()
            .all(|item| item.quality_flags.is_empty())
    {
        "high"
    } else if identity_pass && !package.evidence.is_empty() {
        "medium"
    } else {
        "low"
    }
    .into()
}

fn weighted(icp: i64, signal: i64, persona: i64, evidence: i64) -> i64 {
    ((icp.clamp(0, 100) as f64 * 0.35)
        + (signal.clamp(0, 100) as f64 * 0.30)
        + (persona.clamp(0, 100) as f64 * 0.20)
        + (evidence.clamp(0, 100) as f64 * 0.15))
        .round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Account, ContactPoint, Evidence, ProspectPackage, TargetSegment};

    /// Reapply the current rules to the original qualified cohort without
    /// making requests or modifying its frozen evidence. Counts alone cannot
    /// establish distinct companies or independently verify their citations.
    #[test]
    #[ignore = "requires PROSPECTOR_AUDIT_DB pointing to a private, single-search snapshot"]
    fn replay_frozen_qualification() {
        use rusqlite::{Connection, OpenFlags};
        let path = std::env::var_os("PROSPECTOR_AUDIT_DB").unwrap();
        let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let (run, brief_id): (String, String) = c
            .query_row(
                "SELECT id,brief_id FROM search_runs WHERE (SELECT count(*) FROM search_runs)=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let brief = db::get_search_brief(&c, &brief_id).unwrap();
        let mut q = c.prepare("SELECT account_id FROM search_run_accounts WHERE search_run_id=?1 AND related=0 AND state='qualified'").unwrap();
        let mut total = 0;
        let mut retained = 0;
        let mut domains = HashSet::new();
        for row in q.query_map([&run], |r| r.get::<_, String>(0)).unwrap() {
            let id = row.unwrap();
            if !db::is_search_eligible(&c, &run, &id).unwrap() {
                continue;
            }
            total += 1;
            let p = db::get_package(&c, &id).unwrap();
            let decision = assess_for_search(&p, &brief);
            if decision.state == "qualified" && has_business_contact(&p) {
                retained += 1;
                if std::env::var_os("PROSPECTOR_AUDIT_ROUTES").is_some() {
                    // Join the old verdicts by ID without logging a phone or email.
                    let (primary, usable) = db::verification::routes(&p);
                    eprintln!(
                        "Replay {}",
                        serde_json::json!({"id":id,"primary":primary,"routes":usable.keys().collect::<Vec<_>>()})
                    );
                }
                if let Some(domain) = p.account.domain {
                    domains.insert(domain);
                }
            } else {
                eprintln!("Held for review {id}");
            }
        }
        assert!(total > 0, "no eligible original companies in snapshot");
        eprintln!(
            "Previously eligible {total}, retained {retained}, distinct retained domains {}",
            domains.len()
        );
        if std::env::var_os("PROSPECTOR_AUDIT_ROUTES").is_some() {
            super::replay::audit(&c, &run, total);
        }
    }

    pub(super) fn package() -> ProspectPackage {
        ProspectPackage {
            account: Account {
                id: "a".into(),
                name: "Acme Plumbing".into(),
                domain: Some("acme.example".into()),
                website_url: Some("https://acme.example".into()),
                industry: Some("Plumbing".into()),
                employee_band: None,
                location: Some("United States".into()),
                status: "researched".into(),
                score: None,
                score_label: None,
                researched_at: None,
                created_at: "now".into(),
                saved_at: Some("now".into()),
                favorited_at: None,
                trashed_at: None,
            },
            people: vec![],
            contacts: vec![ContactPoint {
                id: "c".into(),
                account_id: "a".into(),
                person_id: None,
                kind: "company_main".into(),
                value: "+12125550100".into(),
                evidence_id: "e".into(),
                confidence: "medium".into(),
            }],
            evidence: vec![Evidence {
                id: "e".into(),
                account_id: "a".into(),
                source_url: "https://acme.example".into(),
                source_kind: "company_page".into(),
                title: "Emergency plumbing".into(),
                excerpt: "Acme provides 24 hour emergency plumbing. Call now for service. Office: 212-555-0100.".into(),
                retrieved_at: crate::db::now(),
                published_at: None,
                content_hash: "h".into(),
                confidence: "high".into(),
                freshness: "fresh".into(),
                quality_flags: vec![],
            }],
            signals: vec![],
            assessment: None,
            draft: None,
            call_brief: None,
            suppressed: false,
            latest_outcome: None,
            discovery_context: None,
        }
    }

    fn add_second_signal(package: &mut ProspectPackage, brief: &mut SearchBrief) {
        let mut second = package.evidence[0].clone();
        second.id = "schedule".into();
        second.source_kind = "company_page".into();
        second.title = "Appointments".into();
        second.excerpt = "Schedule an appointment at a time that works for your business.".into();
        second.source_url = "https://acme.example/appointments".into();
        package.evidence.push(second);
        brief
            .positive_signals
            .push(crate::signals::rule_from_template(
                crate::signals::template("appointment").unwrap(),
                "pack",
            ));
    }

    #[test]
    fn explicit_branch_on_another_page_overrides_a_bare_homepage_line() {
        let mut p = package();
        p.account.location = Some("Newark, NJ, United States".into());
        p.evidence[0].excerpt = "Office phone 212-555-0100".into();
        assert!(has_business_contact(&p));
        let mut branch = p.evidence[0].clone();
        branch.id = "branch".into();
        branch.source_url = "https://acme.example/locations".into();
        branch.source_kind = "contact_record".into();
        branch.excerpt = "Trenton, NJ 08608 Office 212-555-0100".into();
        p.evidence.push(branch);
        assert!(!has_business_contact(&p));
        p.evidence[1].excerpt = "Trenton, NJ 08608 Office 212-555-0101".into();
        assert!(has_business_contact(&p));
        p.evidence[1].excerpt = "Newark, NJ 07102 Office 212-555-0100".into();
        assert!(has_business_contact(&p));
        p.evidence[1].excerpt = "Trenton, NJ 08608 Office 212-555-0100".into();
        p.evidence[1].quality_flags.push("retired".into());
        assert!(has_business_contact(&p));
    }

    #[test]
    fn scoring_is_deterministic_and_requires_direct_signal() {
        let brief = SearchBrief {
            related_segments: vec![],
            id: "b".into(),
            query: "voice intake for plumbers".into(),
            product_summary: "Voice intake".into(),
            customer_outcome: "Capture calls".into(),
            segments: vec![TargetSegment {
                id: "plumbing".into(),
                label: "Plumbing".into(),
                discovery_category: Some("plumber".into()),
            }],
            geography: "United States".into(),
            company_sizes: vec![],
            target_personas: vec!["Owner".into()],
            positive_signals: vec![crate::models::QualificationRule {
                id: "after_hours".into(),
                label: "After-hours service".into(),
                component: "signal".into(),
                keywords: vec!["24 hour".into(), "emergency".into()],
                points: 100,
                hard_gate: false,
                origin: "pack".into(),
            }],
            exclusions: vec![],
            discovery_lanes: vec![],
            result_limit: 25,
            qualification_threshold: 45,
            quality_band: 4,
            approved: true,
            assumptions: vec![],
            interpreter: "manual_rules".into(),
            model_tag: None,
            model_digest: None,
            prompt_version: crate::models::SEARCH_PROMPT_VERSION.into(),
            created_at: "now".into(),
        };
        let mut package = package();
        assert_eq!(assess_for_search(&package, &brief).state, "needs_review");
        let mut brief = brief;
        add_second_signal(&mut package, &mut brief);
        let result = assess_for_search(&package, &brief);
        assert_eq!(result.state, "qualified");
        assert!(result.assessment.total >= 45);
        assert!(result
            .features
            .iter()
            .any(|item| item.rule_id == "after_hours"));
    }

    pub(super) fn independent_publications() -> (ProspectPackage, SearchBrief) {
        let mut p = package();
        p.account.domain = None;
        p.account.website_url = None;
        p.account.location = Some("Denver, CO, United States".into());
        p.contacts[0].evidence_id = "board".into();
        let base = p.evidence.remove(0);
        for (id, kind, fact, excerpt) in [
            (
                "board",
                "verified_phone_record",
                "phone=+12125550100",
                "Acme Plumbing office +1 212-555-0100",
            ),
            (
                "chamber",
                "verified_phone_record",
                "phone=(212) 555-0100",
                "Acme Plumbing business phone (212) 555-0100",
            ),
            (
                "association",
                "verified_fit_record",
                "rule=after_hours",
                "24 hour emergency plumbing service and dispatch.",
            ),
            (
                "appointments",
                "verified_fit_record",
                "rule=appointment",
                "Schedule an appointment at a time that works for your business.",
            ),
        ] {
            p.evidence.push(Evidence {
                id: id.into(),
                source_url: format!("https://{id}.example/records/53"),
                source_kind: kind.into(),
                excerpt: excerpt.into(),
                title: "Acme Plumbing".into(),
                quality_flags: vec![
                    format!("origin={id}"),
                    "operator=co:53".into(),
                    "location=denver:1".into(),
                    fact.into(),
                ],
                ..base.clone()
            });
        }
        let mut brief = brief_with(
            vec![TargetSegment {
                id: "plumbing".into(),
                label: "Plumbing".into(),
                discovery_category: Some("plumber".into()),
            }],
            &[],
            "United States",
        );
        brief.positive_signals = crate::signals::default_focus();
        (p, brief)
    }

    #[test]
    fn external_phone_and_distinct_fit_work_without_a_site_and_revoke_on_expiry() {
        let (mut p, brief) = independent_publications();
        let decision = assess_for_search(&p, &brief);
        assert_eq!(decision.state, "qualified", "{decision:?}");
        assert_eq!(decision.assessment.total, 71);
        assert_eq!(decision.assessment.persona_fit, 0);
        assert_eq!(
            contact_evidence_ids(&p, &p.contacts[0]),
            vec!["board", "chamber"]
        );
        p.evidence[2]
            .quality_flags
            .push("expires=2000-01-01T00:00:00Z".into());
        assert_ne!(assess_for_search(&p, &brief).state, "qualified");
        assert!(has_business_contact(&p));
        p.evidence[1].retrieved_at = (chrono::Utc::now() - chrono::Duration::days(31)).to_rfc3339();
        assert!(!has_business_contact(&p));
    }

    #[test]
    fn mirrored_unscoped_disputed_or_stale_phones_are_held() {
        let (p, brief) = independent_publications();
        for (index, value) in [
            (0, "origin=BOARD"),
            (0, "origin=unknown"),
            (0, "origin="),
            (1, "operator=co:54"),
            (2, "location=denver:2"),
            (3, "phone=+12125550102"),
        ] {
            let mut candidate = p.clone();
            candidate.evidence[1].quality_flags[index] = value.into();
            assert!(!has_business_contact(&candidate), "{value}");
            assert_ne!(assess_for_search(&candidate, &brief).state, "qualified");
        }
        let mut no_fallback = p.clone();
        no_fallback.account.website_url = Some("https://outage.example/".into());
        assert!(!has_business_contact(&no_fallback));
        for flag in ["retired", "contradictory", "retracted", "expires=bogus"] {
            let mut candidate = p.clone();
            candidate.evidence[1].quality_flags.push(flag.into());
            assert!(!has_business_contact(&candidate));
        }
        let mut third = p.clone();
        let mut conflict = p.evidence[0].clone();
        conflict.id = "correction".into();
        conflict.quality_flags[3] = "phone=+12125550122".into();
        third.evidence.push(conflict);
        assert!(!has_business_contact(&third));
        third.evidence[4].freshness = "stale".into();
        assert!(has_business_contact(&third));
    }

    #[test]
    fn records_and_repeated_facts_do_not_grant_proof_of_fit() {
        let (mut p, brief) = independent_publications();
        p.evidence[2].source_kind = "openstreetmap_record".into();
        assert_ne!(assess_for_search(&p, &brief).state, "qualified");
        p.evidence[2].source_kind = "verified_fit_record".into();
        p.evidence[2].quality_flags[3] = "rule=appointment".into();
        assert_ne!(assess_for_search(&p, &brief).state, "qualified");
        p.evidence[2].quality_flags[3] = "rule=after_hours".into();
        p.evidence[2].excerpt = p.evidence[3].excerpt.clone();
        assert_ne!(assess_for_search(&p, &brief).state, "qualified");
    }

    #[test]
    fn a_matching_host_cannot_rescue_a_wrong_operator_or_off_domain_email() {
        let mut p = package();
        let mut map = p.evidence[0].clone();
        map.id = "map".into();
        map.source_kind = "overture_places_record".into();
        p.evidence.push(map);
        p.evidence[0].excerpt = "Unrelated business has taken over the site.".into();
        assert!(!verified_site(&p));
        assert!(!has_business_contact(&p));
        p.evidence[0].title = "Acme Plumbing".into();
        assert!(verified_site(&p));
        p.contacts[0].kind = "role_email".into();
        p.contacts[0].value = "hello@fakeacme.example".into();
        assert!(!has_business_contact(&p));
    }

    #[test]
    fn map_phone_requires_a_current_company_citation() {
        let mut p = package();
        let mut map = p.evidence[0].clone();
        map.id = "map".into();
        map.source_kind = "openstreetmap_record".into();
        map.source_url = "https://www.openstreetmap.org/node/1".into();
        p.contacts[0].evidence_id = map.id.clone();
        p.evidence.push(map);
        assert!(!has_business_contact(&p));
        p.contacts[0].evidence_id = p.evidence[0].id.clone();
        assert!(has_business_contact(&p));
        p.evidence[0].freshness = "stale".into();
        assert!(!has_business_contact(&p));
    }

    #[test]
    fn bounded_region_provenance_lets_an_untagged_mapped_business_qualify() {
        // The yield bug this guards: an OpenStreetMap element with no addr:*
        // tags used to arrive with location = None. The geography hard gate
        // then resolved "unknown", `state` could never become "qualified", and
        // finalize_search_ranking could never promote it to a strong match,
        // however good the company was. Discovery now records the bounded
        // region the element was found in, which is a fact the query proved.
        let mut package = package();
        package.account.location = Some("Philadelphia metro, Pennsylvania, United States".into());
        package.account.industry = None;
        package.evidence.insert(
            0,
            Evidence {
                id: "osm".into(),
                account_id: "a".into(),
                source_url: "https://www.openstreetmap.org/node/1".into(),
                source_kind: "openstreetmap_record".into(),
                title: "OpenStreetMap discovery record".into(),
                excerpt: "Acme Plumbing: Mapped plumber in the bounded Philadelphia metro sample; location established by the bounded search area, not a published address.".into(),
                retrieved_at: crate::db::now(),
                published_at: None,
                content_hash: "h2".into(),
                confidence: "medium".into(),
                freshness: "fresh".into(),
                quality_flags: vec![],
            },
        );

        let brief = SearchBrief {
            related_segments: vec![],
            id: "b".into(),
            query: "voice intake for plumbers".into(),
            product_summary: "Voice intake".into(),
            customer_outcome: "Capture calls".into(),
            segments: vec![TargetSegment {
                id: "plumber".into(),
                label: "Plumbing services".into(),
                discovery_category: Some("plumber".into()),
            }],
            geography: "Pennsylvania".into(),
            company_sizes: vec![],
            target_personas: vec!["Owner".into()],
            positive_signals: vec![crate::models::QualificationRule {
                id: "after_hours".into(),
                label: "After-hours service".into(),
                component: "signal".into(),
                keywords: vec!["24 hour".into(), "emergency".into()],
                points: 100,
                hard_gate: false,
                origin: "pack".into(),
            }],
            exclusions: vec![],
            discovery_lanes: vec![],
            result_limit: 25,
            qualification_threshold: 45,
            quality_band: 12,
            approved: true,
            assumptions: vec![],
            interpreter: "manual_rules".into(),
            model_tag: None,
            model_digest: None,
            prompt_version: crate::models::SEARCH_PROMPT_VERSION.into(),
            created_at: "now".into(),
        };

        let mut brief = brief;
        add_second_signal(&mut package, &mut brief);
        let result = assess_for_search(&package, &brief);
        let geography_gate = result
            .assessment
            .hard_gates
            .iter()
            .find(|gate| gate.label.starts_with("Geography"))
            .expect("geography gate must exist");
        assert_eq!(
            geography_gate.status, "pass",
            "bounded-region provenance must satisfy the geography gate"
        );
        assert_eq!(result.state, "qualified");
    }

    #[test]
    fn signal_matching_accepts_ordinary_business_phrasing() {
        let text = Text::new(
            "We are open 24 hours a day. Call today to book an appointment with our dispatch team.",
        );
        assert!(matches_keyword(&text, "24 hour"));
        assert!(matches_keyword(&text, "call now"));
        assert!(matches_keyword(&text, "schedule an appointment"));
        assert!(matches_keyword(&text, "dispatcher"));
        // Widening variants must not turn matching into a free-for-all.
        assert!(!matches_keyword(&text, "receptionist"));
        assert!(!matches_keyword(&text, "job openings"));
    }

    #[test]
    fn short_evidence_still_counts_toward_signal_scoring() {
        // The `incomplete` flag fires on any excerpt under 48 characters, and
        // used to disqualify the evidence from signal matching entirely.
        let mut package = package();
        package.evidence[0].excerpt = "24/7 emergency service".into();
        package.evidence[0].quality_flags = vec!["incomplete".into()];
        let ids =
            matching_signal_evidence_ids(&package, &["emergency service".into(), "24 hour".into()]);
        assert_eq!(ids, vec!["e".to_string()]);

        // A contradiction still disqualifies it.
        package.evidence[0].quality_flags = vec!["contradictory".into()];
        assert!(matching_signal_evidence_ids(
            &package,
            &["emergency service".into(), "24 hour".into()]
        )
        .is_empty());
    }

    #[test]
    fn a_missing_location_still_leaves_geography_unknown() {
        // The gate is only satisfied by real provenance. A candidate we cannot
        // place must still not claim to be in the approved geography.
        let mut package = package();
        package.account.location = None;
        package.account.industry = None;
        package.evidence[0].excerpt =
            "Acme provides 24 hour emergency plumbing service to local customers.".into();

        let brief = SearchBrief {
            related_segments: vec![],
            id: "b".into(),
            query: "voice intake for plumbers".into(),
            product_summary: "Voice intake".into(),
            customer_outcome: "Capture calls".into(),
            segments: vec![],
            geography: "Pennsylvania".into(),
            company_sizes: vec![],
            target_personas: vec![],
            positive_signals: vec![],
            exclusions: vec![],
            discovery_lanes: vec![],
            result_limit: 25,
            qualification_threshold: 45,
            quality_band: 12,
            approved: true,
            assumptions: vec![],
            interpreter: "manual_rules".into(),
            model_tag: None,
            model_digest: None,
            prompt_version: crate::models::SEARCH_PROMPT_VERSION.into(),
            created_at: "now".into(),
        };
        let result = assess_for_search(&package, &brief);
        assert_eq!(
            result
                .assessment
                .hard_gates
                .iter()
                .find(|gate| gate.label.starts_with("Geography"))
                .unwrap()
                .status,
            "unknown"
        );
        assert_ne!(result.state, "qualified");
    }

    pub(super) fn brief_with(
        segments: Vec<TargetSegment>,
        personas: &[&str],
        geography: &str,
    ) -> SearchBrief {
        SearchBrief {
            related_segments: vec![],
            id: "b".into(),
            query: "q".into(),
            product_summary: "p".into(),
            customer_outcome: "o".into(),
            segments,
            geography: geography.into(),
            company_sizes: vec![],
            target_personas: personas.iter().map(|value| value.to_string()).collect(),
            positive_signals: vec![],
            exclusions: vec![],
            discovery_lanes: vec![],
            result_limit: 25,
            qualification_threshold: 70,
            quality_band: 4,
            approved: true,
            assumptions: vec![],
            interpreter: "manual_rules".into(),
            model_tag: None,
            model_digest: None,
            prompt_version: crate::models::SEARCH_PROMPT_VERSION.into(),
            created_at: "now".into(),
        }
    }

    #[test]
    fn generic_words_in_a_category_label_do_not_establish_the_segment() {
        let mut package = package();
        package.account.industry = None;
        package.evidence[0].title = "Brightline".into();
        package.evidence[0].excerpt =
            "We help professional services firms grow their brand.".into();
        let law = TargetSegment {
            id: "lawyer".into(),
            label: "Law firms".into(),
            discovery_category: Some("lawyer".into()),
        };
        let result = assess_for_search(&package, &brief_with(vec![law], &[], "United States"));
        assert!(!result
            .features
            .iter()
            .any(|f| f.rule_id == "segment:lawyer"));

        package.evidence[0].excerpt = "Contact our general manager today.".into();
        let general = TargetSegment {
            id: catalog::GENERAL_BUSINESS.into(),
            label: catalog::GENERAL_BUSINESS_LABEL.into(),
            discovery_category: None,
        };
        let result = assess_for_search(
            &package,
            &brief_with(vec![general.clone()], &[], "United States"),
        );
        assert_eq!(result.assessment.icp_fit, 20, "only geography, no segment");

        // A type-scoped discovery record does establish it.
        package.evidence[0].source_kind = "wikidata_record".into();
        let result = assess_for_search(&package, &brief_with(vec![general], &[], "United States"));
        assert!(result
            .features
            .iter()
            .any(|f| f.rule_id == "segment:general_business"));
    }

    #[test]
    fn personas_match_whole_words_only() {
        let mut package = package();
        package.evidence[0].excerpt =
            "Trusted by homeowners across Austin for twenty years.".into();
        assert_eq!(persona_score(&package, &["Owner".into()]), 0);
        package.evidence[0].excerpt = "Meet the owner, Maria Lopez, a master plumber.".into();
        assert_eq!(
            persona_score(&package, &["Owner".into()]),
            0,
            "a general company page is not people evidence"
        );
        package.evidence[0].source_kind = "persona_excerpt".into();
        assert_eq!(persona_score(&package, &["Owner".into()]), 65);
        package.people.push(crate::models::Person {
            id: "p".into(),
            account_id: "a".into(),
            name: "Unknown".into(),
            title: Some(String::new()),
        });
        package.evidence[0].excerpt = "Nothing relevant here at all.".into();
        assert_eq!(
            persona_score(&package, &["Owner".into()]),
            0,
            "an empty title matches nothing"
        );
    }

    #[test]
    fn exclusions_match_whole_phrases() {
        let mut package = package();
        package.evidence[0].excerpt = "Brunch favourites including avocado toast.".into();
        let mut brief = brief_with(vec![], &[], "United States");
        brief.exclusions = vec!["toast pos".into()];
        assert!(assess_for_search(&package, &brief)
            .assessment
            .hard_gates
            .iter()
            .all(|gate| gate.status != "fail"));
        package.evidence[0].excerpt = "Orders run through Toast POS at every register.".into();
        assert!(assess_for_search(&package, &brief)
            .assessment
            .hard_gates
            .iter()
            .any(|gate| gate.status == "fail"));
    }

    #[test]
    fn boilerplate_and_negated_hiring_is_not_a_signal() {
        let mut package = package();
        for excerpt in [
            "Join our team. Careers at Congress Avenue Bistro.",
            "We are not hiring at this time, but check back soon.",
        ] {
            package.evidence[0].excerpt = excerpt.into();
            assert!(
                matching_signal_evidence_ids(&package, &["we are hiring".into(), "hiring".into()])
                    .is_empty(),
                "{excerpt}"
            );
        }
        package.evidence[0].excerpt =
            "We're hiring servers and line cooks for weekend shifts.".into();
        assert_eq!(
            matching_signal_evidence_ids(&package, &["hiring".into()]),
            vec!["e".to_string()]
        );
    }

    #[test]
    fn place_website_needs_identity_corroboration_beyond_trade_terms() {
        let mut p = package();
        p.account.name = "Polar Heating And Air Conditioning".into();
        let mut record = p.evidence[0].clone();
        record.source_kind = "overture_places_record".into();
        record.id = "overture".into();
        record.title = p.account.name.clone();
        p.evidence.push(record);
        p.evidence[0].title = "Acme Heating and Air Conditioning".into();
        let mut brief = brief_with(vec![], &[], "United States");
        brief.positive_signals = crate::signals::default_focus();
        for kind in ["overture_places_record", "openstreetmap_record"] {
            p.evidence[1].source_kind = kind.into();
            let result = assess_for_search(&p, &brief);
            assert_ne!(result.state, "qualified");
            assert!(result
                .rejection_reasons
                .iter()
                .any(|reason| reason.contains("business name")));
        }
        p.evidence[0].title = "Contact Polar HVAC".into();
        assert!(place_site_matches(&p));
        p.evidence[0].freshness = "stale".into();
        assert!(!place_site_matches(&p));
    }

    #[test]
    fn intake_rescore_rejects_questions_prevention_tips_and_customer_stories() {
        let mut package = package();
        let mut brief = brief_with(vec![], &[], "United States");
        brief.positive_signals = crate::signals::default_focus();
        for excerpt in [
            "Do you offer emergency plumbing services?",
            "Our equal opportunity employer has a 24/7 online form for HVAC technicians.",
            "Thank you so much for the after-hours service.",
            "I was able to book an appointment for my furnace.",
            "Call us for immediate service.",
            "Call us for fast repair by a licensed technician.",
            "to schedule service.",
            "We called and scheduled a appointment for an estimate.",
            "When you make an appointment, they show.",
            "They kept my mom’s system running and scheduled service.",
            "Shout out to my plumber for 24/7 service.",
            "I hope to respond within 24 hours.",
            "Emergency Services Provided Within 24 Hours",
            "Please provide notice (at least 24 hours) for cancellations.",
            "24 hours notice is required.",
            "Call Us Now:",
            "Call us at",
            "Open 24 Hours",
            "You may call us to opt out of appointment reminders.",
            "Request service now!",
            "A dispatch fee applies to each visit.",
            "After-hours service scheduled for the following day.",
            "The technical storage is strictly necessary for the legitimate purpose of a service request.",
            "Give us a call today!",
            "Call us now and enjoy our fantastic offers.",
            "A seasonal tune-up is a smart way to reduce emergency repairs.",
            "I called the plumber yesterday. They scheduled an appointment for the next day.",
            "Our technician will explain what to expect during your appointment.",
            "We handle a range of issues in an emergency. Repair instructions follow.",
        ] {
            package.evidence[0].excerpt = excerpt.into();
            let result = assess_for_search(&package, &brief);
            assert_eq!(result.assessment.signal_relevance, 0, "{excerpt}");
        }
        let original_url = package.evidence[0].source_url.clone();
        package.evidence[0].excerpt =
            "Open for emergency plumbing service around the clock.".into();
        for suffix in ["/contact/employment/", "/testimonials", "/careers/apply"] {
            package.evidence[0].source_url = format!("{original_url}{suffix}");
            let decision = assess_for_search(&package, &brief);
            assert_eq!(decision.assessment.signal_relevance, 0, "{suffix}");
        }
        package.evidence[0].source_url = original_url;
        package.evidence[0].excerpt =
            "Do you offer emergency service? We provide emergency repairs every day.".into();
        let result = assess_for_search(&package, &brief);
        assert!(result.features.iter().any(|f| f.rule_id == "after_hours"));
        assert_ne!(result.state, "qualified");
    }

    #[test]
    fn historical_paragraph_and_new_sentence_cannot_double_count_the_same_claim() {
        let mut package = package();
        let mut brief = brief_with(vec![], &[], "United States");
        brief.positive_signals = crate::signals::default_focus();
        let old = &mut package.evidence[0];
        old.source_kind = "rule_excerpt".into();
        old.excerpt = "Welcome to Acme. Call us for 24/7 service.".into();
        let mut new = old.clone();
        new.id = "current".into();
        new.excerpt = "Call us for 24/7 service.".into();
        package.evidence.push(new);
        let result = assess_for_search(&package, &brief);
        assert_eq!(
            result
                .features
                .iter()
                .filter(|f| f.component == "signal")
                .count(),
            1
        );
        assert_ne!(result.state, "qualified");
    }

    #[test]
    fn one_sentence_cannot_satisfy_two_rules() {
        let mut package = package();
        package.evidence.push(package.evidence[0].clone());
        package.evidence[1].id = "e2".into();
        let mut brief = brief_with(vec![], &[], "United States");
        for (id, keyword) in [("first", "emergency"), ("second", "call now")] {
            brief
                .positive_signals
                .push(crate::models::QualificationRule {
                    id: id.into(),
                    label: id.into(),
                    component: "signal".into(),
                    keywords: vec![keyword.into()],
                    points: 45,
                    hard_gate: false,
                    origin: "pack".into(),
                });
        }
        let result = assess_for_search(&package, &brief);
        let awarded = result
            .features
            .iter()
            .filter(|feature| feature.component == "signal")
            .count();
        assert_eq!(
            awarded, 1,
            "two copies of one sentence are one piece of evidence"
        );
    }

    #[test]
    fn an_unmatched_required_rule_keeps_the_candidate_out_of_qualified() {
        let mut brief = brief_with(vec![], &[], "United States");
        brief.qualification_threshold = 10;
        brief
            .positive_signals
            .push(crate::models::QualificationRule {
                id: "after_hours".into(),
                label: "After hours".into(),
                component: "signal".into(),
                keywords: vec!["24 hour".into()],
                points: 100,
                hard_gate: false,
                origin: "pack".into(),
            });
        let mut package = package();
        add_second_signal(&mut package, &mut brief);
        assert_eq!(assess_for_search(&package, &brief).state, "qualified");
        brief
            .positive_signals
            .push(crate::models::QualificationRule {
                id: "portal".into(),
                label: "Patient portal".into(),
                component: "signal".into(),
                keywords: vec!["patient portal".into()],
                points: 45,
                hard_gate: true,
                origin: "pack".into(),
            });
        let result = assess_for_search(&package, &brief);
        assert_eq!(result.state, "needs_review");
        assert!(result
            .rejection_reasons
            .iter()
            .any(|reason| reason.contains("Required signal not found")));
    }

    #[test]
    fn geography_compares_states_and_metros() {
        let mut package = package();
        package.account.location = Some("Haddonfield, New Jersey, United States".into());
        package.evidence[0].excerpt = "Serving patients from Philadelphia, Pennsylvania.".into();
        let gate = |package: &ProspectPackage, geography: &str| {
            assess_for_search(package, &brief_with(vec![], &[], geography))
                .assessment
                .hard_gates
                .iter()
                .find(|gate| gate.label.starts_with("Geography"))
                .unwrap()
                .status
                .clone()
        };
        assert_eq!(
            gate(&package, "Pennsylvania"),
            "fail",
            "a location recorded in another state excludes, whatever the pages mention"
        );
        assert_eq!(gate(&package, "New Jersey"), "pass");
        package.account.location = Some("Austin metro, Texas, United States".into());
        assert_eq!(gate(&package, "Austin, TX"), "pass");
        assert_eq!(gate(&package, "Texas"), "pass");
        // Same state, different metro: not enough to exclude a business that
        // may serve both.
        assert_eq!(gate(&package, "Houston"), "unknown");
        // "United States" as a bare location no longer satisfies a city request.
        package.account.location = Some("United States".into());
        package.evidence[0].excerpt = "Plumbing.".into();
        assert_eq!(gate(&package, "Austin, TX, United States"), "unknown");
        package.account.location = Some("Portland, OR, United States".into());
        assert_eq!(gate(&package, "Portland, ME"), "fail");
        package.account.location = Some("Augusta, ME, United States".into());
        assert_eq!(gate(&package, "Portland, ME"), "unknown");
        package.account.location = Some("Portland, ME, United States".into());
        assert_eq!(gate(&package, "Portland, ME"), "pass");
    }

    /// Addresses as the map source writes them, from the live evaluation: a
    /// Pennsylvania search listed dentists in New Jersey and Delaware because
    /// "Cherry Hill, NJ, United States" named no state the app could place.
    #[test]
    fn a_two_letter_state_before_the_country_places_the_business() {
        let mut package = package();
        package.evidence[0].excerpt = "Family dentistry near Philadelphia.".into();
        let gate = |package: &ProspectPackage, geography: &str| {
            assess_for_search(package, &brief_with(vec![], &[], geography))
                .assessment
                .hard_gates
                .iter()
                .find(|gate| gate.label.starts_with("Geography"))
                .unwrap()
                .status
                .clone()
        };
        for elsewhere in [
            "Cherry Hill, NJ, United States",
            "Wilmington, DE, United States",
        ] {
            package.account.location = Some(elsewhere.into());
            assert_eq!(gate(&package, "Pennsylvania"), "fail", "{elsewhere}");
        }
        package.account.location = Some("Glen Mills, PA, United States".into());
        assert_eq!(gate(&package, "Pennsylvania"), "pass");
        // A suburb the metro table does not list is still in the right state.
        package.account.location = Some("Gilbert, AZ, United States".into());
        assert_eq!(gate(&package, "Phoenix, AZ"), "pass");
        package.account.location = Some("Pittsburgh metro, Pennsylvania, United States".into());
        package.evidence[0].excerpt = "Family dentistry.".into();
        assert_ne!(gate(&package, "Philadelphia"), "pass");
    }

    /// Every quote here was credited as evidence in the live evaluation and
    /// says nothing of the kind.
    #[test]
    fn quotes_the_live_evaluation_wrongly_credited_no_longer_count() {
        let keywords = |id: &str| {
            crate::signals::template(id)
                .unwrap()
                .keywords
                .iter()
                .map(|value| value.to_string())
                .collect::<Vec<_>>()
        };
        let mut package = package();
        for (rule, excerpt) in [
            ("call_first", "These are the seven warnings that mean 'call today,' and the first steps to take."),
            ("after_hours", "From a routine pumping to an emergency call in Roxborough Park."),
            ("after_hours", "Same day service during normal business hours."),
            ("compliance_obligations", "Close GDPR Cookie Settings Privacy Overview"),
            (
                "admin_hiring",
                "Office Manager Patty brings over 20 years of practice management experience to the team.",
            ),
            (
                "admin_hiring",
                "Whether it is our doctors providing the highest quality treatments or our front desk ensuring you are greeted with a warm smile, our team is here for you.",
            ),
            (
                "distributed_team",
                "Our offices are staffed with a dedicated dental team of experts",
            ),
            (
                "accepting_submissions",
                "Hybrid, LLC is not accepting unsolicited submissions for motion pictures, television programs, series, online media, or any other products or services at this time.",
            ),
            (
                "accepting_submissions",
                "UNSOLICITED SUBMISSIONS POLICY Black Bear Pictures, LLC and its employees and contractors do not accept, review, or consider any unsolicited ideas, screenplays, works, content, writings, or other creative materials",
            ),
            (
                "represents_creators",
                "Morrison and Emily Marr (Screenwriters) Joel Bunkowske, George Escobar",
            ),
            // Customer reviews credited as a shift-based workforce in run 6.
            (
                "shift_workforce",
                "Portions were generous, our waitress was spot on, and our drinks were full all the time.",
            ),
            (
                "shift_workforce",
                "Quick Tips for Cafe Sua Our most popular drink! Dark roasted coffee using a Vietnamese metal drip filter.",
            ),
            (
                "represents_creators",
                "series, on the life of John Bunyan, author of The Pilgrim's Progress. Winner of two Gold Crown Awards.",
            ),
        ] {
            package.evidence[0].excerpt = excerpt.into();
            assert!(
                matching_signal_evidence_ids(&package, &keywords(rule)).is_empty(),
                "{rule}: {excerpt}"
            );
        }
        // The genuine statements of the same things still count.
        for (rule, excerpt) in [
            (
                "admin_hiring",
                "We are hiring a dental assistant and a front office coordinator.",
            ),
            ("compliance_obligations", "Our practice is fully HIPAA compliant."),
            ("shift_workforce", "Now hiring full time and part time line cooks."),
            (
                "distributed_team",
                "With offices in Akron and Dayton, our team serves all of Ohio.",
            ),
            (
                "represents_creators",
                "Elaine Devlin Literary, Inc. is a theatrical literary agency representing writers in the areas of theatre, opera, film and television.",
            ),
            ("online_ordering", "Fresh cookies baked daily. Order online for pickup."),
        ] {
            package.evidence[0].excerpt = excerpt.into();
            assert!(
                !matching_signal_evidence_ids(&package, &keywords(rule)).is_empty(),
                "{rule}: {excerpt}"
            );
        }
    }

    /// A candidate held back by an unconfirmed check used to be listed as a
    /// near match with no reason given.
    #[test]
    fn an_unconfirmed_gate_is_given_as_a_reason() {
        let mut package = package();
        package.account.location = None;
        package.evidence[0].excerpt = "Plumbing and drain cleaning.".into();
        let result = assess_for_search(&package, &brief_with(vec![], &[], "Denver, CO"));
        assert!(result
            .rejection_reasons
            .iter()
            .any(|reason| reason.contains("geography is not explicit")));
    }

    #[test]
    fn an_application_written_title_never_counts_as_evidence() {
        let mut package = package();
        package.evidence[0].source_kind = "workflow_after_hours".into();
        package.evidence[0].title = "After-hours service evidence".into();
        package.evidence[0].excerpt =
            "We do not offer emergency service; all work is booked by email.".into();
        assert!(matching_signal_evidence_ids(
            &package,
            &["after hours".into(), "emergency service".into()]
        )
        .is_empty());
    }

    #[test]
    fn detected_technologies_count_as_signals_and_competitor_exclusions() {
        let mut package = package();
        package.evidence[0].source_kind = "technology_detected".into();
        package.evidence[0].title = "Website technology: Toast POS".into();
        package.evidence[0].excerpt = crate::technology::describe(
            crate::technology::find("toast").unwrap(),
            &url::Url::parse("https://acme.example/").unwrap(),
        );
        assert_eq!(
            matching_signal_evidence_ids(&package, &["toasttab".into()]),
            vec!["e".to_string()]
        );
        let mut brief = brief_with(vec![], &[], "United States");
        brief.exclusions = vec!["toast pos".into()];
        assert!(assess_for_search(&package, &brief)
            .assessment
            .hard_gates
            .iter()
            .any(|gate| gate.status == "fail"));
    }
}
