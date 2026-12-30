//! Locations are never collapsed into the winning account. Operator links
//! are scoped to one approved run and can be revised without moving notes.
use super::*;
use crate::qualification;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const REGISTERED_INTAKE: &str = "Active business and trade matched to an official record.";
const REGISTERED_REVIEW: &str = "Active registered operator.";

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v[k].as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "unknown")
}
fn key(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub(crate) fn scoped(
    c: &Connection,
    run: &str,
    id: &str,
    b: &SearchBrief,
) -> AppResult<SearchBrief> {
    let mut result = b.clone();
    let related = c.query_row(
        "SELECT related FROM search_run_accounts WHERE search_run_id=?1 AND account_id=?2",
        params![run, id],
        |r| r.get::<_, bool>(0),
    )?;
    if related {
        result.segments = std::mem::take(&mut result.related_segments);
    }
    result.related_segments.clear();
    Ok(result)
}

fn group(r: &DiscoveryResult, id: &str) -> String {
    let name = [" - ", " – ", " — "]
        .iter()
        .fold(r.company_name.as_str(), |s, sep| {
            s.split_once(sep).map_or(s, |(head, _)| head)
        });
    let mut brand = accounts::business_name_key(&name.replace('&', " and "));
    let domain = r
        .domain
        .as_deref()
        .and_then(normalize_domain)
        .filter(|d| accounts::company_host(d));
    if let Some((host, _)) = domain.as_deref().and_then(|s| s.split_once('.')) {
        // Keep franchisees visible as distinct offices while investigating
        // a shared brand that adds different local services to each name.
        let stem = accounts::business_name_key(host);
        if stem.len() >= 4 && brand.starts_with(&stem) {
            brand = stem;
        }
    }
    let link = domain.or_else(|| r.business_phone.as_deref().and_then(normalize_us_phone));
    match link {
        Some(v) if brand.len() >= 4 => format!("brand:{}", key(&format!("{brand}|{v}"))),
        _ => id.to_owned(),
    }
}

pub(crate) fn observe(
    c: &Connection,
    run: &str,
    id: &str,
    r: &DiscoveryResult,
    cached: Option<&str>,
) -> AppResult<()> {
    let v = r.provenance.as_ref().unwrap_or(&Value::Null);
    let registry_date = field(v, "registryCheckedAt");
    let stamp = registry_date
        .or(cached)
        .map(str::to_owned)
        .unwrap_or_else(now);
    if registry_date.is_some()
        && !crate::dates::parse(&stamp).is_ok_and(|when| {
            when <= time::OffsetDateTime::now_utc()
                && when > time::OffsetDateTime::now_utc() - time::Duration::days(30)
        })
    {
        return Ok(());
    }
    let source_id = r
        .source_external_id
        .as_deref()
        .or(r.external_id.as_deref())
        .unwrap_or(&r.source_url);
    let data = serde_json::to_string(r)?;
    let prior:Option<(String,String)>=c.prepare_cached("SELECT observed_at,details_json FROM business_observations WHERE account_id=?1 AND source=?2 AND record_key=?3 ORDER BY observed_at DESC LIMIT 1")?.query_row(params![id,r.source,source_id],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
    if prior
        .as_ref()
        .is_some_and(|(date, _)| date.as_str() > stamp.as_str())
    {
        return Ok(());
    }
    // Store a new source edition once. Reading the same in-memory index
    // again must never resurrect a withdrawn citation or change its date.
    let replay = registry_date.is_some() && prior.as_ref().is_some_and(|(date, _)| date == &stamp);
    if !replay && prior.as_ref().is_none_or(|(_, old)| old != &data) {
        cached_write(
            c,
            "INSERT OR IGNORE INTO business_observations VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                Uuid::new_v4().to_string(),
                id,
                r.source,
                source_id,
                stamp,
                data
            ],
        )?;
    }
    let group = group(r, id);
    let loc = r.location.as_deref().unwrap_or("");
    let expiry = field(v, "expiration")
        .or_else(|| field(v, "expires"))
        .map(|expiry| {
            if expiry.len() == 10 {
                format!("{expiry}T23:59:59Z")
            } else {
                expiry.to_owned()
            }
        });
    let timely = expiry.as_deref().is_none_or(|d| {
        crate::dates::parse(d).is_ok_and(|when| when > time::OffsetDateTime::now_utc())
    });
    // Do not stamp an observation with this account's identity simply
    // because a caller supplied its id. Corroboration must match the office.
    let scope_matches = if v.is_null() || cached.is_some() {
        false
    } else {
        let account = get_account(c, id)?;
        let key = |s: &str| accounts::business_name_key(&s.replace('&', " and "));
        let source_name = key(&r.company_name);
        !source_name.is_empty()
            && key(&account.name) == source_name
            && account.location.as_deref().is_some_and(|here| {
                (!here.is_empty() && here.eq_ignore_ascii_case(loc))
                    || accounts::local_address(here)
                        .zip(accounts::local_address(loc))
                        .is_some_and(|(a, b)| a == b)
            })
    };
    let authority = timely
        && scope_matches
        && field(v, "operatorId").is_some()
        && cached.is_none()
        && v["authoritative"] == true
        && v["verifiedTrade"] == true
        && (v["active"] == true || v["status"] == "active")
        && !loc.is_empty();
    let org_id = field(v, "operatorId")
        .filter(|_| authority)
        .map(|s| format!("org:{}:{}", r.source, key(s)));
    let bad = matches!(
        field(v, "status"),
        Some("closed" | "permanently_closed" | "inactive" | "suspended")
    ) || v["active"] == false;
    let (status, reason) = if bad {
        (
            "excluded",
            "This source no longer shows an active business. Check current ownership.",
        )
    } else if authority {
        ("confirmed", REGISTERED_INTAKE)
    } else {
        ("pending", "Checking business, trade and ownership.")
    };
    let operator = org_id.as_deref().unwrap_or(id);
    cached_write(c,"INSERT INTO operator_decisions(search_run_id,account_id,operator_id,group_key,state,reason,updated_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7)
        ON CONFLICT(search_run_id,account_id) DO UPDATE SET
          operator_id=excluded.operator_id,state=excluded.state,reason=excluded.reason,updated_at=excluded.updated_at,
          revision=operator_decisions.revision+1
        WHERE excluded.state<>'pending' AND (operator_decisions.state<>excluded.state OR operator_decisions.operator_id<>excluded.operator_id)",
        params![run,id,operator,group,status,reason,stamp])?;
    let withdrawn = field(v, "status") == Some("unconfirmed");
    let reason = if withdrawn {
        let msg = "The active register no longer confirms this office. Checking ownership.";
        cached_write(c,"UPDATE operator_decisions SET state='pending',reason=?3,revision=revision+1,updated_at=?4
            WHERE search_run_id=?1 AND account_id=?2 AND state='confirmed'",params![run,id,msg,stamp])?;
        msg
    } else {
        reason
    };
    if bad || withdrawn {
        cached_write(
            c,
            "UPDATE operator_decisions SET primary_contact_id=NULL,usable_json='{}'
            WHERE search_run_id=?1 AND account_id=?2",
            params![run, id],
        )?;
        cached_write(c,"UPDATE search_run_accounts SET state='needs_review',result_tier='near_match',rank=NULL,assessment_ok=0,
            rejection_reasons_json=json_array(?3) WHERE search_run_id=?1 AND account_id=?2 AND state='qualified'",params![run,id,reason])?;
    }
    if group!=id && c.prepare_cached("SELECT EXISTS(SELECT 1 FROM operator_decisions WHERE search_run_id=?1 AND group_key=?2 AND account_id<>?3)")?.query_row(params![run,group,id],|row|row.get::<_,bool>(0))? {
        cached_write(c,"UPDATE operator_decisions SET operator_id=group_key,state='provisional',
        reason='Shared brand and contact details. Checking independent ownership.',revision=revision+1,updated_at=?3,
        primary_contact_id=NULL,usable_json='{}'
        WHERE search_run_id=?1 AND group_key=?2 AND operator_id=account_id AND state IN ('pending','confirmed')",params![run,group,stamp])?;
        cached_write(c,"UPDATE search_run_accounts SET state='needs_review',result_tier='near_match',rank=NULL,assessment_ok=0,
            rejection_reasons_json='[\"Checking ownership of related locations.\"]'
            WHERE search_run_id=?1 AND state='qualified' AND account_id IN
            (SELECT account_id FROM operator_decisions WHERE search_run_id=?1 AND group_key=?2 AND state='provisional')",params![run,group])?;
    }
    if cached.is_some() || v.is_null() || replay {
        return Ok(());
    }
    // Metadata is supplied by our source adapters, never by the offer,
    // generated text, or a directory excerpt. A retrieval failure does not
    // reach this path and cannot renew or withdraw an earlier observation.
    if v["profileChecked"] != true
        && !v["phoneIndependent"].as_bool().unwrap_or_default()
        && v["facts"].as_array().is_none_or(Vec::is_empty)
        && !bad
        && !authority
        && prior.as_ref().is_none_or(|(_, old)| old == &data)
    {
        return Ok(());
    }
    if v["profileChecked"] != true {
        retire_source(c, id, &r.source_url, Some("verified_identity_record"))?;
        retire_source(c, id, &r.source_url, Some("verified_phone_record"))?;
    }
    retire_source(c, id, &r.source_url, Some("verified_fit_record"))?;
    if bad
        || withdrawn
        || !scope_matches
        || loc.is_empty()
        || normalize_public_url(&r.source_url).is_none()
    {
        return Ok(());
    }
    let scope = key(&format!("office:{id}"));
    let store = |kind: &str, origin: &str, excerpt: &str, tag: String| -> AppResult<String> {
        let mut flags = vec![
            format!("origin={origin}"),
            format!("operator={id}"),
            format!("location={scope}"),
            tag,
        ];
        if let Some(when) = &expiry {
            flags.push(format!("expires={when}"));
        }
        if kind == "verified_phone_record" {
            if let Some(origin) = field(v, "phoneUpstream") {
                flags.push(format!("upstream={origin}"));
            }
        }
        flags.push(format!("record={source_id}"));
        let eid = upsert_evidence(c, id, &r.source_url, kind, &r.source, excerpt, "high")?;
        c.execute(
            "UPDATE evidence SET quality_flags=?1,retrieved_at=?4,first_seen_at=min(COALESCE(first_seen_at,?4),?4) WHERE account_id=?2 AND id=?3",
            params![serde_json::to_string(&flags)?, id, eid,stamp],
        )?;
        Ok(eid)
    };
    if authority {
        store(
            "verified_identity_record",
            &r.source,
            &format!(
                "{} · {loc} · {} · {}",
                r.company_name,
                field(v, "category").unwrap_or("Registered trade"),
                r.reason
            ),
            format!("registered={operator}"),
        )?;
    }
    if let (Some(origin), Some(phone)) = (
        field(v, "phoneOrigin").filter(|_| {
            v["phoneIndependent"] == true
                && v["profileChecked"] != true
                && accounts::local_address(loc).is_some()
        }),
        r.business_phone.as_deref().and_then(normalize_us_phone),
    ) {
        let eid = store(
            "verified_phone_record",
            origin,
            &format!("{} · {loc} · Business line {phone}", r.company_name),
            format!("phone={phone}"),
        )?;
        add_contact(c, id, "company_main", &phone, &eid, "medium")?;
    }
    if let Some(facts) = v["facts"].as_array() {
        for fact in facts {
            if let (Some(rule), Some(excerpt), Some(origin)) = (
                field(fact, "rule"),
                field(fact, "excerpt"),
                field(fact, "origin").or_else(|| field(v, "phoneOrigin")),
            ) {
                store(
                    "verified_fit_record",
                    origin,
                    excerpt,
                    format!("rule={rule}"),
                )?;
            }
        }
    }
    Ok(())
}

/// Intake can confirm thousands of operators before the first crawl. Keep
/// those counts current even if a site-less operator never qualifies. The
/// watch workflow re-evaluates qualified rows with the full route policy.
pub(crate) fn expire_registrations(c: &Connection) -> AppResult<()> {
    c.execute("UPDATE operator_decisions AS d
        SET state='pending',reason='Registration needs another check.',revision=revision+1,
          primary_contact_id=NULL, usable_json='{}',updated_at=?1
        WHERE d.state='confirmed' AND d.reason IN (?2,?3)
          AND NOT EXISTS (SELECT 1 FROM search_run_accounts AS a
            WHERE a.search_run_id=d.search_run_id AND a.account_id=d.account_id AND a.state='qualified')
          AND NOT EXISTS (SELECT 1 FROM evidence AS e
            WHERE e.account_id=d.account_id AND e.source_kind='verified_identity_record'
              AND e.retired_at IS NULL AND e.freshness='fresh'
              AND julianday(e.retrieved_at) BETWEEN julianday(?1)-30 AND julianday(?1)
              AND EXISTS (SELECT 1 FROM json_each(e.quality_flags) WHERE value='registered='||d.operator_id)
              AND NOT EXISTS (SELECT 1 FROM json_each(e.quality_flags)
                WHERE (value LIKE 'expires=%' AND coalesce(julianday(substr(value,9)),0)<=julianday(?1))
                   OR value IN ('stale','contradictory','retired','retracted','conflict','expired')))",
        params![now(),REGISTERED_INTAKE,REGISTERED_REVIEW])?;
    Ok(())
}

type Routes = (Option<String>, BTreeMap<String, Vec<String>>);

pub(crate) fn routes(pkg: &ProspectPackage) -> Routes {
    select_routes(pkg, None)
}

fn select_routes(
    pkg: &ProspectPackage,
    decision: Option<&qualification::SearchQualification>,
) -> Routes {
    let invitation = decision.is_some_and(|d| {
        d.assessment.hard_gates.iter().any(|g| {
            matches!(
                g.label.as_str(),
                "Official query route" | "Literary query permission"
            )
        })
    });
    let policy = decision
        .and_then(|d| (d.state == "qualified").then_some(d))
        .and_then(|d| {
            d.features
                .iter()
                .find(|f| matches!(f.rule_id.as_str(), "tv_route" | "literary_route"))
        });
    let mut contacts = BTreeMap::new();
    let mut sorted = vec![];
    for contact in &pkg.contacts {
        let mut refs = qualification::contact_evidence_ids(pkg, contact);
        if invitation {
            let Some(route) = policy.filter(|f| f.value.eq_ignore_ascii_case(&contact.value))
            else {
                continue;
            };
            // An otherwise valid business contact is not a submission route.
            // Require a live citation to the invited channel in this policy.
            if contact.account_id != pkg.account.id
                || pkg.suppressed
                || !contact.kind.ends_with("email")
                || !crate::research::contacts::query_address(&pkg.account, &contact.value)
                || !pkg.evidence.iter().any(|row| {
                    route.evidence_ids.contains(&row.id)
                        && qualification::official(pkg, row)
                        && crate::research::contacts::contains_email(&row.excerpt, &contact.value)
                })
            {
                continue;
            }
            refs.clone_from(&route.evidence_ids);
            refs.sort_unstable();
            refs.dedup();
        } else if contact.value.split_once('@').is_some_and(|(local, _)| {
            matches!(
                local,
                "query" | "queries" | "submissions" | "pitches" | "scripts"
            )
        }) {
            continue;
        }
        if refs.is_empty() {
            continue;
        }
        let priority = match contact.kind.as_str() {
            "role_email" => 0,
            "company_main" => 1,
            "work_email" => 2,
            _ => 3,
        };
        let newest = pkg
            .evidence
            .iter()
            .filter(|ev| refs.contains(&ev.id))
            .map(|ev| ev.retrieved_at.as_str())
            .max();
        sorted.push((
            priority,
            std::cmp::Reverse(newest),
            &contact.value,
            &contact.id,
        ));
        contacts.insert(contact.id.clone(), refs);
    }
    (
        sorted.into_iter().min().map(|(_, _, _, id)| id.clone()),
        contacts,
    )
}

/// Revalidate the current search and require the saved decision to
/// authorize the same invitation. A successful lookup never widens access.
pub(crate) fn permitted_routes(c: &Connection, pkg: &ProspectPackage) -> AppResult<Routes> {
    if pkg.suppressed || pkg.account.trashed_at.is_some() {
        return Ok(Routes::default());
    }
    let Some(context) = &pkg.discovery_context else {
        return Ok(routes(pkg));
    };
    let run = &context.search_run_id;
    let (brief_id,stored):(String,Option<String>)=c.query_row(
        "SELECT r.brief_id, (SELECT d.usable_json FROM operator_decisions d WHERE d.search_run_id=r.id AND d.account_id=?2 AND d.state='confirmed') FROM search_runs r WHERE r.id=?1",
        params![run,pkg.account.id], |r|Ok((r.get(0)?,r.get(1)?)))?;
    let brief = scoped(c, run, &pkg.account.id, &get_search_brief(c, &brief_id)?)?;
    if !brief.approved {
        return Ok(Routes::default());
    }
    let decision = qualification::assess_for_search(pkg, &brief);
    let (primary, mut usable) = select_routes(pkg, Some(&decision));
    if qualification::invitation_search(&brief) {
        if decision.state != "qualified" {
            return Ok(Routes::default());
        }
        let prior: BTreeMap<String, Vec<String>> =
            serde_json::from_str(stored.as_deref().unwrap_or("{}"))?;
        usable.retain(|id, refs| {
            prior
                .get(id)
                .is_some_and(|old| refs.iter().all(|r| old.contains(r)))
        });
    }
    Ok((primary.filter(|id| usable.contains_key(id)), usable))
}

pub(crate) fn details(c: &Connection, run: &str, id: &str) -> rusqlite::Result<Option<Value>> {
    let row=c.prepare_cached("SELECT state,reason,operator_id,primary_contact_id,updated_at,revision FROM operator_decisions WHERE search_run_id=?1 AND account_id=?2")?
        .query_row(params![run,id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?))).optional()?;
    let Some((state, reason, operator, primary, updated, revision)) = row else {
        return Ok(None);
    };
    let mut places = vec![];
    if operator != id {
        places=c.prepare_cached("SELECT a.id,a.name,a.location FROM operator_decisions d JOIN accounts a ON a.id=d.account_id
            WHERE d.search_run_id=?1 AND d.operator_id=?2 ORDER BY a.location,a.id")?
            .query_map(params![run,operator],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"location":r.get::<_,Option<String>>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
    }
    Ok(Some(
        json!({"state":state,"operatorId":operator,"reason":reason,"primaryContactId":primary,"locations":places,"updatedAt":updated,"revision":revision}),
    ))
}

pub(crate) fn assess(
    c: &Connection,
    run: &str,
    pkg: &ProspectPackage,
    decision: &mut qualification::SearchQualification,
) -> AppResult<()> {
    let account = &pkg.account;
    let id = &account.id;
    let prior:Option<(String,String,String)>=c.query_row("SELECT state,operator_id,reason FROM operator_decisions WHERE search_run_id=?1 AND account_id=?2",
      params![run,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let (old, operator, why) =
        prior.unwrap_or_else(|| ("pending".into(), id.clone(), String::new()));
    let (primary, usable) = select_routes(pkg, Some(decision));
    let site = qualification::verified_site(pkg);
    let confirmed_phone = account.domain.is_none() && !usable.is_empty();
    let in_scope = decision
        .features
        .iter()
        .any(|f| f.rule_id.starts_with("segment:") && !f.evidence_ids.is_empty())
        || decision.features.iter().any(|f| f.rule_id == "tv_format");
    let mismatched = decision.assessment.hard_gates.iter().any(|g| {
        g.status == "fail"
            && (g.label.contains("Geography")
                || g.label.contains("size")
                || g.label.contains("exclusions"))
    });
    let registered = pkg.evidence.iter().any(|e| {
        e.source_kind == "verified_identity_record"
            && qualification::current(e)
            && e.quality_flags
                .iter()
                .any(|s| s.strip_prefix("registered=") == Some(operator.as_str()))
    });
    let (status, reason) =
        if old == "provisional" || old == "excluded" && why.starts_with("This source") {
            (old.as_str(), why.as_str())
        } else if mismatched {
            ("excluded", "The company is outside the approved search.")
        } else if registered {
            ("confirmed", REGISTERED_REVIEW)
        } else if confirmed_phone && in_scope {
            (
                "confirmed",
                "Independent sources agree on this operator, location and business phone.",
            )
        } else if site && (in_scope || decision.state == "qualified") {
            (
                "confirmed",
                "The company website corroborates this business and its market.",
            )
        } else if pkg
            .evidence
            .iter()
            .any(|e| e.source_kind == "verified_phone_record")
        {
            (
                "pending",
                "Waiting for two independent sources to agree on the business phone.",
            )
        } else {
            (
                "pending",
                "The public records still need independent confirmation.",
            )
        };
    let conflict = if operator.starts_with("org:") {
        c.query_row("SELECT EXISTS(SELECT 1 FROM operator_decisions d JOIN search_run_accounts a
        ON a.account_id=d.account_id AND a.search_run_id=d.search_run_id WHERE d.search_run_id=?1 AND d.operator_id=?2 AND d.account_id<>?3
        AND a.state='qualified' AND a.related=(SELECT related FROM search_run_accounts WHERE search_run_id=?1 AND account_id=?3))",params![run,operator,id],|r|r.get(0))?
    } else {
        false
    };
    if (status != "confirmed" || conflict) && decision.state == "qualified" {
        decision.state = "needs_review".into();
        decision.rejection_reasons.insert(
            0,
            if conflict {
                "Another location represents this operator in Qualified.".into()
            } else {
                reason.into()
            },
        );
    }
    let show = status == "confirmed" && !conflict && !pkg.suppressed;
    c.execute("INSERT INTO operator_decisions(search_run_id,account_id,operator_id,group_key,state,reason,primary_contact_id,usable_json,updated_at)
        VALUES(?1,?2,?3,?2,?4,?5,?6,?7,?8)
        ON CONFLICT(search_run_id,account_id) DO UPDATE SET state=excluded.state,reason=excluded.reason,
        primary_contact_id=excluded.primary_contact_id,usable_json=excluded.usable_json,updated_at=excluded.updated_at,revision=revision+1
        WHERE state<>excluded.state OR reason<>excluded.reason OR primary_contact_id IS NOT excluded.primary_contact_id OR usable_json<>excluded.usable_json",
        params![run,id,operator,status,reason,primary.filter(|_|show),if show{serde_json::to_string(&usable)?}else{"{}".into()},now()])?;
    Ok(())
}

// Never hold the project connection across a network request. Compare the
// input again so a late response cannot be applied to a different office.
pub(crate) async fn lookup(state: &crate::AppState, run: &str, account: &Account) -> AppResult<()> {
    let Some(location) = account.location.as_deref() else {
        return Ok(());
    };
    let id = &account.id;
    let observation = |c: &Connection| -> AppResult<Option<String>> {
        Ok(c.query_row("SELECT details_json FROM business_observations WHERE account_id=?1 AND source IN ('Overture Places','OpenStreetMap',?2,
            'Oregon Construction Contractors Board','NYC Department of Buildings','California Contractors State License Board')
        ORDER BY source NOT IN ('Overture Places','OpenStreetMap'), observed_at DESC LIMIT 1",
        params![id,crate::overture::WA_LABEL],|r|r.get(0)).optional()?)
    };
    let version = |c: &Connection| -> AppResult<_> {
        Ok(c.query_row(
            "SELECT d.revision,a.updated_at,b.json,
       (SELECT max(retrieved_at) FROM evidence WHERE account_id=a.id),ra.related
       FROM operator_decisions d JOIN accounts a ON a.id=d.account_id
       JOIN search_runs r ON r.id=d.search_run_id JOIN search_briefs b ON b.id=r.brief_id
       JOIN search_run_accounts ra ON ra.account_id=a.id AND ra.search_run_id=r.id
       WHERE d.search_run_id=?1 AND d.account_id=?2",
            params![run, id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            },
        )
        .optional()?)
    };
    let (raw, before) = {
        let c = state.connection()?;
        let Some(raw) = observation(&c)? else {
            return Ok(());
        };
        (
            raw,
            (version(&c)?, crate::workflow::check_version(&c, run, id)?),
        )
    };
    let listed: DiscoveryResult = serde_json::from_str(&raw)?;
    let v = listed.provenance.as_ref().unwrap_or(&Value::Null);
    let trade = field(v, "category").unwrap_or(&listed.reason);
    let registry = if listed.source == crate::overture::WA_LABEL {
        crate::overture::refresh_washington(&state.client, &listed).await
    } else {
        crate::overture::registry_lookup(
            &state.client,
            &account.name,
            location,
            trade,
            listed.business_phone.as_deref(),
            field(v, "addressKey"),
        )
        .await
    };
    // A recheck of a direct feed is not a second source. If a license
    // changes hands, never attach the replacement business to this office.
    let registry = registry.map(|mut rows| {
        if v["locationBasis"] == "registered_address" {
            rows.retain(|row| {
                row.source == listed.source
                    && row.source_external_id == listed.source_external_id
                    && row.location == listed.location
                    && row.company_name == listed.company_name
            });
            for row in &mut rows {
                if let Some(meta) = row.provenance.as_mut() {
                    meta["locationBasis"] = json!("registered_address");
                    meta["verifiedTrade"] = v["verifiedTrade"].clone();
                    if v["phoneConflict"] == true {
                        meta["phoneConflict"] = json!(true);
                        meta["phoneIndependent"] = json!(false);
                        row.business_phone = None;
                    }
                }
            }
        }
        rows
    });
    let mut records = crate::public_claims::lookup(&state.client, account, &listed).await;
    let source_error = match registry {
        Ok(rows) => {
            records.extend(rows);
            None
        }
        Err(error) => Some(error),
    };
    if records.is_empty() {
        return source_error.map_or(Ok(()), Err);
    }
    let mut c = state.connection()?;
    let tx = c.transaction()?;
    if !crate::workflow::lookup_allowed(&tx, run, id)?
        || (version(&tx)?, crate::workflow::check_version(&tx, run, id)?) != before
        || observation(&tx)?.as_ref() != Some(&raw)
        || search_run_is_cancelled(&tx, run)?
        || get_package(&tx, id)?.suppressed
    {
        return Ok(());
    }
    for r in records {
        observe(&tx, run, id, &r, None)?;
    }
    tx.commit()?;
    source_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::ranking_brief;

    fn office(i: usize) -> DiscoveryResult {
        DiscoveryResult {
            source: "OpenStreetMap".into(),
            company_name: "Fable Creek Plumbing".into(),
            domain: Some("fable.example".into()),
            website_url: Some("https://fable.example/".into()),
            external_id: Some(i.to_string()),
            source_external_id: Some(i.to_string()),
            source_url: format!("https://www.openstreetmap.org/node/{i}"),
            reason: "Plumbing services".into(),
            business_phone: None,
            provenance: None,
            location: Some(format!("Town {i}, Colorado, United States")),
            identity_confidence: Some("medium".into()),
        }
    }
    fn page(c: &Connection, run: &str, filter: &str) -> SearchRun {
        get_search_page(
            c,
            run,
            &SearchPageRequest {
                audience: "original".into(),
                view: "all".into(),
                focus: "all".into(),
                order: "rank".into(),
                filter: filter.into(),
                offset: 0,
                limit: 100,
            },
        )
        .unwrap()
    }
    #[test]
    fn five_locations_remain_searchable_when_three_operators_are_identified() {
        let mut c = open(Path::new(":memory:")).unwrap();
        let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
        let ids: Vec<String> = (0..5)
            .map(|i| import_discovery_result(&mut c, &run, &office(i)).unwrap())
            .collect();
        let first = page(&c, &run, "");
        assert_eq!(first.accounts.len(), 1);
        let counts = first.page.unwrap().original;
        assert_eq!(
            (counts.locations, counts.provisional, counts.confirmed),
            (5, 1, 0)
        );
        assert_eq!(page(&c, &run, "Town 4").accounts[0].account.id, ids[4]);
        for (i, owner) in ["A", "A", "A", "B", "C"].iter().enumerate() {
            let mut claim = office(i);
            claim.source = "Licensing authority".into();
            claim.provenance = Some(
                json!({"operatorId":owner,"authoritative":true,"status":"active","verifiedTrade":true}),
            );
            observe(&c, &run, &ids[i], &claim, None).unwrap();
            update_quality_flags(&c, &ids[i]).unwrap();
            crate::workflow::reassess(&c, &run, &ids[i]).unwrap();
        }
        let second = page(&c, &run, "");
        assert_eq!(second.accounts.len(), 3);
        let counts = second.page.unwrap().original;
        assert_eq!(
            (counts.locations, counts.provisional, counts.confirmed),
            (5, 0, 3)
        );
        let mut bytes = Vec::new();
        export_stream(&c, &mut bytes).unwrap();
        let mut target = open(Path::new(":memory:")).unwrap();
        restore_stream(&mut target, &bytes[..]).unwrap();
        for id in &ids {
            assert_eq!(
                details(&target, &run, id).unwrap(),
                details(&c, &run, id).unwrap()
            );
        }
        assert!(
            target
                .query_row("SELECT count(*) FROM operator_history", [], |r| r
                    .get::<_, i64>(0))
                .unwrap()
                >= 5
        );
    }
    #[test]
    fn no_site_corroboration_rechecks_withdrawal_and_recovery_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("trial.sqlite3");
        let mut c = open(&file).unwrap();
        let mut brief = ranking_brief(4);
        brief.segments.push(TargetSegment {
            id: "plumbing".into(),
            label: "Plumbing".into(),
            discovery_category: Some("plumber".into()),
        });
        brief.positive_signals = crate::signals::default_focus();
        let run = create_search_run(&c, &brief).unwrap().id;
        let mut first = office(0);
        first.domain = None;
        first.website_url = None;
        first.business_phone = Some("303-555-0141".into());
        first.provenance = Some(
            json!({"phoneIndependent":true,"phoneOrigin":"survey","facts":[
                {"rule":"after_hours","excerpt":"24 hour emergency plumbing service and dispatch."},
                {"rule":"appointment","excerpt":"Schedule an appointment at a time that works for your business."}
            ]}),
        );
        let id = import_discovery_result(&mut c, &run, &first).unwrap();
        let mut other = first.clone();
        other.source = "Trade board".into();
        other.source_url = "https://board.example/records/217".into();
        let check = |c: &Connection, ok: bool| {
            crate::workflow::reassess(c, &run, &id).unwrap();
            let p = get_package_for_run(c, &id, Some(&run)).unwrap();
            assert_eq!(routes(&p).0.is_some(), ok);
            assert_eq!(
                crate::workflow::check_route(c, &p, Some(&run)).is_ok(),
                ok,
                "{:?}",
                p.discovery_context
            );
            assert_eq!(is_search_eligible(c, &run, &id).unwrap(), ok);
        };
        check(&c, false);
        other.provenance = Some(json!({"phoneIndependent":true,"phoneOrigin":"survey"}));
        observe(&c, &run, &id, &other, None).unwrap();
        check(&c, false);
        other.provenance =
            Some(json!({"phoneIndependent":true,"phoneOrigin":"board","phoneUpstream":"survey"}));
        observe(&c, &run, &id, &other, None).unwrap();
        check(&c, false);
        other.provenance = Some(json!({"phoneIndependent":true,"phoneOrigin":"board"}));
        other.location = Some("Town 2, Colorado, United States".into());
        observe(&c, &run, &id, &other, None).unwrap();
        check(&c, false);
        other.location = first.location.clone();
        for (value, ok) in [
            (Some("+13035550141"), true),
            (None, false),
            (Some("+13035550141"), true),
            (Some("+13035550142"), false),
        ] {
            other.business_phone = value.map(str::to_owned);
            observe(&c, &run, &id, &other, None).unwrap();
            drop(c);
            c = open(&file).unwrap();
            check(&c, ok);
        }
    }
    #[test]
    fn replaying_an_index_cannot_renew_or_restore_an_old_registration() {
        let mut c = open(&std::path::PathBuf::from(":memory:")).unwrap();
        let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
        let mut row = office(1);
        let stamp = crate::dates::stamp(time::OffsetDateTime::now_utc() - time::Duration::hours(5));
        row.source = crate::overture::WA_LABEL.into();
        row.provenance = Some(json!({"operatorId":"label","registryCheckedAt":stamp,
           "active":true,"authoritative":true,"verifiedTrade":true}));
        let id = import_discovery_result(&mut c, &run, &row).unwrap();
        let identity = || {
            c.query_row("SELECT retrieved_at FROM evidence WHERE account_id=?1 AND source_kind='verified_identity_record' AND retired_at IS NULL",[&id], |r|r.get::<_,String>(0)).optional().unwrap()
        };
        assert_eq!(identity().as_ref(), Some(&stamp));
        observe(&c, &run, &id, &row, None).unwrap();
        assert_eq!(identity().as_ref(), Some(&stamp));
        expire_registrations(&c).unwrap();
        assert_eq!(page(&c, &run, "").accounts.len(), 1);
        let states = || {
            c.query_row(
                "SELECT state FROM operator_decisions WHERE search_run_id=?1 AND account_id=?2",
                params![run, id],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        };
        assert_eq!(states(), "confirmed");
        c.execute("UPDATE evidence SET quality_flags=json_insert(quality_flags,'$[#]','expires=2001-01-01T00:00:00Z') WHERE source_kind='verified_identity_record' AND account_id=?1",[&id]).unwrap();
        expire_registrations(&c).unwrap();
        assert_eq!(states(), "pending");
        row.provenance.as_mut().unwrap()["registryCheckedAt"] = json!(now());
        observe(&c, &run, &id, &row, None).unwrap();
        assert_eq!(states(), "confirmed");
        let mut missing = row.clone();
        missing.provenance =
            Some(json!({"operatorId":"label","status":"unconfirmed","registryCheckedAt":now()}));
        observe(&c, &run, &id, &missing, None).unwrap();
        observe(&c, &run, &id, &row, None).unwrap();
        assert_eq!(identity(), None);
        assert_eq!(
            c.query_row(
                "SELECT state FROM operator_decisions WHERE search_run_id=?1 AND account_id=?2",
                params![run, id],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "pending"
        );
    }

    #[test]
    fn switching_to_paged_results_preserves_group_counts_and_filtering() {
        let mut c = open(Path::new(":memory:")).unwrap();
        let run = create_search_run(&c, &ranking_brief(4)).unwrap().id;
        for i in 0..61 {
            let mut r = office(i);
            if i == 0 {
                r.location = Some("Alpine, Colorado, United States".into());
            }
            if i > 1 {
                r.company_name = format!("Independent shop {i}");
            }
            import_discovery_result(&mut c, &run, &r).unwrap();
            if i >= 59 {
                let overview = get_search_overview(&c, &run).unwrap();
                assert_eq!(overview.page.is_some(), i == 60);
                let view = page(&c, &run, "");
                assert_eq!(view.accounts.len(), i);
                assert_eq!(view.page.unwrap().original.discovered, i as i64 + 1);
                assert_eq!(page(&c, &run, "Alpine").accounts.len(), 1);
            }
        }
    }
}
