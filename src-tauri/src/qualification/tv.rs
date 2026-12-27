//! Only the producer's own, current instructions can authorize a TV query.
//! A directory entry establishes a candidate type, never permission. This
//! intentionally does not infer permission to send scripts or other material.
use std::sync::LazyLock;

use chrono::{Datelike, Utc};
use regex::Regex;

use super::{current, official, SearchQualification};
use crate::matcher::Text;
use crate::models::{
    CitedReason, Evidence, FitAssessment, FitFeature, HardGate, ProspectPackage, SearchBrief,
};

static QUERY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bquer(?:y|ies)\b").unwrap());
static FORMAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(tv|television|episodic|series pilots?|tv pilots?)\b").unwrap()
});
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z0-9._%+\-]+@([a-z0-9.\-]+\.[a-z]{2,})\b").unwrap());
static INVITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(accept(?:s|ing)?|welcome[sd]?|invite[sd]?|inviting|open to|take|taking|send|submit|email|may (?:send|submit)|open call for|open for)\b(?:\s+[a-z]+){0,8}\s+quer(?:y|ies)\b|\bquer(?:y|ies)(?:\s+[a-z]+){0,8}\s+(?:welcome|invited|accepted|open)\b").unwrap()
});
static RESTRICTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"\b(?:(?:agents?|agents? or managers?|representation|referrals?|invitations?|represented writers?|solicited (?:queries|submissions)|members?|residents?) (?:only|required|must)|only (?:accept |consider |review )?(?:[a-z]+ ){0,5}(?:agents?|representatives?|referrals?|represented writers?|by invitation|by referral)|must (?:be represented|come (?:from|through)|be submitted (?:by|through)|have an agent)|(?:through|via|by|from) (?:your |an? |licensed |registered )*(?:agents?|managers?|attorneys?|representatives?|represented writers?|agented writers?)|by (?:invitation|referral)|represented writers only|invitation only|agented (?:queries|submissions|writers) only)\b"
).unwrap()
});
static REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"\b(?:not|no|never|cannot|unable|don t|doesn t|won t|aren t|isn t|can t)(?: [a-z]+){0,9} (?:quer(?:y|ies)|submissions?|pitches|ideas|proposals?|unsolicited materials?)\b|\b(?:quer(?:y|ies)|submissions?|pitches)(?: [a-z]+){0,6} (?:not accepted|not open|not welcome|will not be|are not|unavailable|prohibited|not permitted)\b"
).unwrap()
});
static NO_AGENT_REQUIRED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"\b(?:no (?:agent|representation|referral|manager) (?:is )?(?:needed|required)|(?:agent|representation|referral|manager) (?:is )?not (?:needed|required))\b"
).unwrap()
});
static WINDOW_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(20[0-9]{2})\b").unwrap());

fn any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

fn producer(row: &Evidence) -> bool {
    let text = Text::new(&row.excerpt);
    [
        "production company",
        "production studio",
        "we produce television",
        "we produce TV",
        "television producer",
        "TV producer",
        "we develop television",
        "production house",
    ]
    .iter()
    .any(|needle| text.affirms(needle))
        && !any(
            &row.excerpt.to_ascii_lowercase(),
            &["talent agency", "literary agency", "management agency"],
        )
}

#[derive(Default)]
struct Policy<'a> {
    producer: Option<&'a Evidence>,
    permission: Option<&'a Evidence>,
    television: Option<&'a Evidence>,
    route: Option<(&'a Evidence, String)>,
    forms: Vec<&'a Evidence>,
    form_instructions: Vec<&'a str>,
    restriction: Option<(&'a Evidence, &'static str)>,
    dated: Option<&'a Evidence>,
}

impl<'a> Policy<'a> {
    fn inspect(&mut self, package: &ProspectPackage, row: &'a Evidence) {
        if !current(row) || row.account_id != package.account.id {
            return;
        }
        if row.source_kind == "wikidata_record" && producer(row) {
            self.producer = Some(row);
            return;
        }
        if !official(package, row)
            || !matches!(
                row.source_kind.as_str(),
                "company_page"
                    | "contact_page"
                    | "company_news"
                    | "tv_policy"
                    | "tv_form"
                    | "rule_excerpt"
            )
        {
            return;
        }
        if producer(row) {
            self.producer = Some(row);
        }
        if row.source_kind == "tv_form" {
            // An actual form with an unrelated purpose (e.g. a screenplay
            // upload) does not provide a channel for written queries.
            let labels = crate::matcher::normalized(&row.excerpt);
            if !any(
                &labels,
                &[
                    "upload",
                    "attachment",
                    "attach file",
                    "screenplay",
                    "script submission",
                ],
            ) {
                self.forms.push(row);
            }
            return;
        }
        // Do not combine an unrelated TV credit with a film invitation.
        // Policy checks are bounded to the original sentence, never titles.
        for sentence in row
            .excerpt
            .split(['\n', '!', '?', ';'])
            .flat_map(|s| s.split(". "))
        {
            let raw = sentence.to_ascii_lowercase();
            // The local part of an address such as queries@... is not
            // evidence that unsolicited queries are accepted.
            let normalized = crate::matcher::normalized(&EMAIL.replace_all(&raw, " "));
            let text = NO_AGENT_REQUIRED.replace_all(&normalized, " ");
            let query = QUERY.is_match(&text);
            let policy = query
                || (row.source_kind == "tv_policy"
                    && any(
                        &text,
                        &[
                            "deadline",
                            "window",
                            "closed until",
                            "reopen",
                            "film only",
                            "films only",
                            "no television",
                            "no tv",
                        ],
                    ))
                || any(
                    &text,
                    &[
                        "submission",
                        "pitch",
                        "unsolicited",
                        "script",
                        "proposal",
                        "idea",
                    ],
                );
            if RESTRICTION.is_match(&text) {
                self.restriction =
                    Some((row, "A representative, referral or invitation is required."));
            }
            if !policy {
                continue;
            }
            if any(
                &text,
                &[
                    "closed",
                    "paused",
                    "suspended",
                    "on hold",
                    "window has ended",
                    "no longer open",
                ],
            ) {
                self.restriction = Some((
                    row,
                    "The company says its query or submission window is closed.",
                ));
            } else if REFUSAL.is_match(&text) {
                self.restriction = Some((
                    row,
                    "The company restricts or declines unsolicited queries or submissions.",
                ));
            } else if any(
                &text,
                &[
                    "film only",
                    "films only",
                    "features only",
                    "feature films only",
                    "only accept film",
                    "only accept feature",
                    "no tv",
                    "no television",
                    "not tv",
                    "not television",
                ],
            ) {
                self.restriction = Some((row, "The policy excludes television projects."));
            }
            if any(
                &text,
                &[
                    "deadline",
                    "closes ",
                    "closing ",
                    "until ",
                    "opens ",
                    "between ",
                    "window",
                    "by invitation",
                ],
            ) || WINDOW_YEAR.is_match(&text)
            {
                if WINDOW_YEAR.captures_iter(&text).any(|c| {
                    c[1].parse::<i32>()
                        .is_ok_and(|year| year < Utc::now().year())
                }) {
                    self.restriction =
                        Some((row, "This call for submissions refers to a past year."));
                } else {
                    self.dated = Some(row);
                }
            }
            if !query {
                continue;
            }
            if !FORMAT.is_match(&text)
                && any(
                    &text,
                    &[
                        "film",
                        "feature",
                        "music",
                        "press",
                        "media inquiries",
                        "publicity",
                        "careers",
                    ],
                )
            {
                continue;
            }
            let invited = INVITE.is_match(&text);
            if invited {
                self.permission = Some(row);
                if FORMAT.is_match(&text) {
                    self.television = Some(row);
                }
            }
            if any(
                &text,
                &[
                    "query form",
                    "queries via",
                    "queries using",
                    "use the form",
                    "form below",
                    "submission form",
                ],
            ) {
                self.form_instructions.push(&row.source_url);
            }
            // Read the actual address from the same published query
            // instruction. A generic footer address on another line is not a route.
            if invited
                || any(
                    &text,
                    &[
                        "queries to",
                        "queries at",
                        "for queries",
                        "query letters to",
                        "query email",
                    ],
                )
            {
                if let Some(email) = EMAIL.captures_iter(&raw).find(|c| {
                    let prefix = &raw[..c.get(0).unwrap().start()];
                    let address = &c[0];
                    let direct = [
                        " at", " to", " via", " email", " address", " queries", " query",
                        " letters",
                    ]
                    .iter()
                    .any(|suffix| prefix.trim_end_matches([' ', ':', '-']).ends_with(suffix))
                        || prefix.trim_end().ends_with(':');
                    direct
                        && QUERY.is_match(prefix)
                        && !any(
                            prefix,
                            &["press", "publicity", "media inquiries", "legal", "careers"],
                        )
                        && !["press@", "jobs@", "media@", "legal@", "careers@"]
                            .iter()
                            .any(|role| address.starts_with(role))
                        && crate::db::normalize_email(address).is_some()
                        && package.account.domain.as_ref().is_some_and(|domain| {
                            c[1] == **domain || c[1].ends_with(&format!(".{domain}"))
                        })
                }) {
                    self.route = Some((row, email[0].to_owned()));
                }
            }
        }
    }
}

pub(super) fn assess(
    package: &ProspectPackage,
    brief: &SearchBrief,
    mut hard_gates: Vec<HardGate>,
) -> SearchQualification {
    let mut policy = Policy::default();
    for item in &package.evidence {
        policy.inspect(package, item);
    }
    if policy.route.is_none() {
        if let Some(&form) = policy.forms.iter().find(|form| {
            QUERY.is_match(&form.excerpt.to_ascii_lowercase())
                || policy.form_instructions.contains(&form.source_url.as_str())
        }) {
            policy.route = Some((form, form.source_url.clone()));
        }
    }
    let mut features = Vec::new();
    let mut check =
        |id: &str, label: &str, confirmed: Option<&Evidence>, passed: String, missing: &str| {
            hard_gates.push(HardGate {
                label: label.into(),
                status: if confirmed.is_some() {
                    "pass"
                } else {
                    "unknown"
                }
                .into(),
                reason: if confirmed.is_some() {
                    passed.clone()
                } else {
                    missing.into()
                },
            });
            if let Some(row) = confirmed {
                features.push(FitFeature {
                    rule_id: id.into(),
                    label: passed,
                    component: if id.starts_with("segment:") {
                        "icp"
                    } else {
                        "signal"
                    }
                    .into(),
                    value: "present".into(),
                    points_awarded: 25,
                    evidence_ids: vec![row.id.clone()],
                    confidence: "high".into(),
                });
            }
        };
    check(
        "segment:tv_production",
        "Production company",
        policy.producer,
        "Identified as a production company.".into(),
        "Could not establish that this organization produces shows.",
    );
    check(
        "tv_queries",
        "Open queries",
        policy.permission,
        "The company explicitly invites queries.".into(),
        "No invitation to query was found on the company's own website.",
    );
    check(
        "tv_format",
        "TV eligibility",
        policy.television,
        "The invitation covers television projects.".into(),
        "The query invitation does not explicitly cover television.",
    );
    let route = policy.route.as_ref();
    let route_label = route
        .map(|(_, address)| format!("Query only via {address}. No permission to send scripts or attachments is inferred."))
        .unwrap_or_default();
    check(
        "tv_route",
        "Official query route",
        route.map(|(item, _)| *item),
        route_label,
        "No published query address or submission form was verified.",
    );
    if let Some((row, reason)) = policy.restriction.or_else(|| {
        policy.dated.map(|row| {
            (
                row,
                "Verify the submission window on the official site before querying.",
            )
        })
    }) {
        hard_gates.push(HardGate {
            label: "Current eligibility".into(),
            status: if policy.restriction.is_some() {
                "fail"
            } else {
                "unknown"
            }
            .into(),
            reason: reason.into(),
        });
        features.push(FitFeature {
            rule_id: "tv_restriction".into(),
            label: reason.into(),
            component: "policy".into(),
            value: "restricted".into(),
            points_awarded: 0,
            evidence_ids: vec![row.id.clone()],
            confidence: "high".into(),
        });
    }
    let failed = hard_gates.iter().any(|gate| gate.status == "fail");
    let mut rejection_reasons = hard_gates
        .iter()
        .filter(|gate| gate.status == "fail")
        .chain(hard_gates.iter().filter(|gate| gate.status == "unknown"))
        .map(|gate| gate.reason.clone())
        .collect::<Vec<_>>();
    if !rejection_reasons.is_empty() {
        // Never display an actionable channel when eligibility is unresolved.
        features.retain(|f| f.rule_id != "tv_route" && (!failed || f.rule_id != "tv_queries"));
        if let Some(gate) = hard_gates
            .iter_mut()
            .find(|gate| gate.label == "Official query route" && gate.status == "pass")
        {
            gate.reason = "The route is withheld until all eligibility checks pass.".into();
        }
    }
    let total = if failed {
        0
    } else {
        features.iter().map(|f| f.points_awarded).sum()
    };
    let state = if failed {
        "rejected"
    } else if !rejection_reasons.is_empty() || total < brief.qualification_threshold {
        if rejection_reasons.is_empty() {
            rejection_reasons.push("The approved threshold was not reached.".into());
        }
        "needs_review"
    } else {
        "qualified"
    };
    let reasons = features
        .iter()
        .map(|f| CitedReason {
            text: f.label.clone(),
            evidence_ids: f.evidence_ids.clone(),
        })
        .collect();
    SearchQualification {
        assessment: FitAssessment {
            hard_gates,
            icp_fit: i64::from(policy.producer.is_some()) * 100,
            signal_relevance: if failed {
                0
            } else {
                i64::from(policy.television.is_some()) * 100
            },
            persona_fit: 0,
            evidence_contactability: i64::from(policy.route.is_some() && state == "qualified")
                * 100,
            total,
            reasons,
        },
        features,
        state: state.into(),
        evidence_confidence: super::evidence_confidence(package, policy.producer.is_some()),
        rejection_reasons,
    }
}

#[cfg(test)]
mod tests {
    use crate::eval_fixtures::{package_for, Site};
    use crate::local_model::interpret_search_brief;
    use crate::models::{ProspectPackage, SearchBrief};
    use crate::qualification::assess_for_search;
    use crate::signals::{is_tv_query, is_tv_search};

    const QUERY: &str = "Find production companies that take open queries for TV shows";
    const INVITATION: &str = "We accept unsolicited queries for original TV series. Send queries to queries@fictionalstudio.example.";
    async fn fixture() -> (ProspectPackage, SearchBrief) {
        let brief = interpret_search_brief(QUERY, None, "United States", 10, None)
            .await
            .unwrap();
        let site = Site{
            name:"Fictional Studio", location:"United States",
            record:("wikidata_record","Recorded in Wikidata as a television production company operating in the United States."),
            relevant:true, pages:&[("/submissions","Guidelines",INVITATION)],
        };
        (package_for(&site, &brief), brief)
    }

    #[tokio::test]
    async fn producers_are_not_representatives_and_do_not_need_a_local_model() {
        let (package, brief) = fixture().await;
        assert!(is_tv_query(
            "Which TV producers welcome unsolicited query letters?"
        ));
        assert!(is_tv_search(&brief));
        assert!(!is_tv_query(
            "I am a screenwriter with a television pilot looking for literary representation"
        ));
        assert!(!is_tv_query(
            "I sell a scheduling service to TV production companies"
        ));
        assert!(brief
            .discovery_lanes
            .iter()
            .any(|lane| lane.mode == "automatic" && lane.source == "wikidata"));
        assert!(!brief
            .positive_signals
            .iter()
            .any(|rule| rule.id == "represents_creators"));
        let result = assess_for_search(&package, &brief);
        assert_eq!(result.state, "qualified", "{:?}", result.rejection_reasons);
        assert!(result.features.iter().any(|f| f.rule_id == "tv_route"
            && f.label.contains("queries@fictionalstudio.example")
            && f.label.contains("No permission")));
        assert!(result.features.iter().all(|f| !f.evidence_ids.is_empty()));
    }

    #[tokio::test]
    async fn permission_and_route_are_independent_and_must_be_official() {
        let (mut package, brief) = fixture().await;
        package.evidence.truncate(2);
        package.evidence[1].excerpt =
            "We welcome queries about original television shows. Please use the query form.".into();
        assert_eq!(assess_for_search(&package, &brief).state, "needs_review");
        let mut form = package.evidence[1].clone();
        form.id = "published-form".into();
        form.source_kind = "tv_form".into();
        form.excerpt = "Submit a TV query".into();
        package.evidence.push(form);
        assert_eq!(assess_for_search(&package, &brief).state, "qualified");
        package.evidence[2].excerpt = "Pilot title\nSubmit pitch".into();
        assert_eq!(assess_for_search(&package, &brief).state, "qualified");
        package.evidence[2].excerpt = "Upload screenplay. Submit pitch".into();
        assert_eq!(assess_for_search(&package, &brief).state, "needs_review");
        package.evidence[2].excerpt = "Submit a TV query".into();
        package.evidence[2].source_url = "https://other.example/form".into();
        assert_eq!(assess_for_search(&package, &brief).state, "needs_review");
        package.evidence[1].excerpt = INVITATION.into();
        package.evidence[1].retrieved_at =
            (chrono::Utc::now() - chrono::Duration::days(8)).to_rfc3339();
        assert_eq!(assess_for_search(&package, &brief).state, "needs_review");
        package.evidence[1].retrieved_at = crate::db::now();
        package.evidence[1].freshness = "stale".into();
        assert_ne!(assess_for_search(&package, &brief).state, "qualified");
        package.evidence[1].freshness = "fresh".into();
        package.evidence[1].source_url = "https://fictionalstudio.example.other.example/".into();
        assert_ne!(assess_for_search(&package, &brief).state, "qualified");
    }

    #[tokio::test]
    async fn closed_expired_restricted_and_wrong_format_overrule_an_invitation() {
        let (mut package, brief) = fixture().await;
        package.evidence.truncate(2);
        package.evidence[1].excerpt =
            format!("{INVITATION} No agent required. Do not send scripts or attachments.");
        assert_eq!(assess_for_search(&package, &brief).state, "qualified");
        for restriction in [
            "Our query window is currently closed.",
            "We are not accepting unsolicited queries.",
            "We do not accept unsolicited submissions.",
            "Queries must come through a licensed agent.",
            "We accept queries from represented writers only.",
            "We accept queries by referral only.",
            "Submissions are for feature films only.",
            "The query deadline was July 15, 2020.",
        ] {
            package.evidence[1].excerpt = format!("{INVITATION} {restriction}");
            let rejected = assess_for_search(&package, &brief);
            assert_eq!(
                rejected.state, "rejected",
                "{restriction}: {:?}",
                rejected.rejection_reasons
            );
            assert!(rejected
                .features
                .iter()
                .any(|f| f.rule_id == "tv_restriction"));
            assert!(!rejected.features.iter().any(|f| f.rule_id == "tv_route"));
        }
        for unclear in [
            "Contact us at info@fictionalstudio.example to learn about our TV shows.",
            "We welcome queries about feature films at queries@fictionalstudio.example. Our television credits include a drama series.",
            "We accept open TV queries. General press inquiries go to press@fictionalstudio.example.",
            "We accept TV queries until December 1 at queries@fictionalstudio.example.",
            "We welcome unsolicited TV queries at queries@other.example.",
            "We accept TV scripts at queries@fictionalstudio.example.",
            "We welcome TV queries, press inquiries to press@fictionalstudio.example.",
            "We invite open TV queries. Send film queries to film@fictionalstudio.example.",
        ] {
            package.evidence[1].excerpt=unclear.into();
            assert_ne!(assess_for_search(&package,&brief).state,"qualified","{unclear}");
        }
    }
}
