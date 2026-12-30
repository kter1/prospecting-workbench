//! Public register editions. A professional license is not an organization ID.
use super::*;
use crate::{models::DiscoveryLane, overture::Batch};
use serde::{Deserialize, Serialize};

const FEEDS:[(&str,Source,&str);3]=[
    ("or_ccb",Source::Or,"Oregon registrations. A trade in the name needs independent confirmation."),
    ("ny_dob",Source::Ny,"NYC licensed plumbers. The license belongs to an individual. Check the listed business separately."),
    ("ca_cslb",Source::Ca,"Optional local California license master. A mailing address does not prove service territory.")
];

fn supports(s: Source, area: &str, trades: &[String]) -> bool {
    if !trades
        .iter()
        .any(|t| t == "plumber" || (s != Source::Ny && t == "hvac"))
    {
        return false;
    }
    if s == Source::Ca && std::env::var_os("PROSPECTOR_CSLB_LICENSE_MASTER_CSV").is_none() {
        return false;
    }
    if matches!(
        matcher::normalized(area).as_str(),
        "" | "united states"
            | "us"
            | "u s"
            | "america"
            | "usa"
            | "nationwide"
            | "united states of america"
    ) {
        return true;
    }
    regions::place(area)
        .zip(regions::place(s.state()))
        .is_some_and(|(a, b)| a.state == b.state)
}

pub(crate) fn registry_lanes(area: &str, trades: &[String]) -> Vec<DiscoveryLane> {
    FEEDS
        .into_iter()
        .filter(|(_, s, _)| supports(*s, area, trades))
        .map(|(id, s, scope)| DiscoveryLane {
            source: id.into(),
            id: id.into(),
            label: s.label().into(),
            mode: "automatic".into(),
            reason: "Find registered businesses, including those without a website.".into(),
            limitation: scope.into(),
        })
        .collect()
}

#[derive(Deserialize, Serialize)]
struct Cursor {
    scope: String,
    edition: String,
    after: String,
}

pub(crate) async fn registry_batch(
    client: &Client,
    feed: &str,
    area: &str,
    trades: &[String],
    cursor: Option<&str>,
) -> AppResult<Batch> {
    let (_, s, _) = FEEDS
        .into_iter()
        .find(|(id, s, _)| feed == *id && supports(*s, area, trades))
        .ok_or_else(|| error("Register outside approved market."))?;
    let (index, bytes, stamp) = cached(s, client).await?;
    let area = area.to_owned();
    let trades = trades.to_owned();
    let prior = cursor.map(serde_json::from_str).transpose()?;
    tokio::task::spawn_blocking(move || {
        let mut batch = page(&index, s, &area, &trades, prior, 192)?;
        batch.bytes = bytes;
        for (_, r) in &mut batch.rows {
            stamp_record(r, &stamp);
        }
        Ok(batch)
    })
    .await
    .map_err(|_| error("License processing interrupted."))?
}
fn page(
    index: &Index,
    s: Source,
    area: &str,
    trades: &[String],
    prior: Option<Cursor>,
    limit: usize,
) -> AppResult<Batch> {
    let city = regions::requested_city(area);
    let metro = regions::place(area).and_then(|p| p.metro);
    let scope = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(s.label(), area, trades, "v1"))?)
    );
    if prior
        .as_ref()
        .is_some_and(|c| c.scope != scope || c.after.len() != 64)
    {
        return Err(error("Invalid register checkpoint."));
    }
    let mut eligible = vec![];
    let mut owners = HashMap::new();
    let mut disputed = std::collections::HashSet::new();
    for ((name, town), entries) in index {
        for e in entries {
            if let Some(phone) = &e.phone {
                let office = (name, town, &e.address);
                if owners
                    .insert(phone, office)
                    .is_some_and(|other| other != office)
                {
                    disputed.insert(phone);
                }
            }
        }
        if city.as_ref().is_some_and(|c| c != town)
            || metro.is_some_and(|m| {
                regions::place(&format!("{town}, {}", s.state())).and_then(|p| p.metro) != Some(m)
            })
        {
            continue;
        }
        for e in entries {
            if e.expiration
                .is_some_and(|date| date < time::OffsetDateTime::now_utc().date())
            {
                continue;
            }
            let Some(trade) = trades
                .iter()
                .find(|t| (e.plumber && *t == "plumber") || (e.hvac && *t == "hvac"))
            else {
                continue;
            };
            let key = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&(&e.id, name, town, &e.address))?)
            );
            eligible.push((key, trade, e));
        }
    }
    eligible.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if eligible.windows(2).any(|v| v[0].0 == v[1].0) {
        return Err(error("Duplicate license keys. Review this edition."));
    }
    let mut hash = Sha256::new();
    for (key, trade, e) in &eligible {
        hash.update(serde_json::to_vec(&(
            key,
            trade,
            &e.phone,
            e.expiration,
            &e.class,
        ))?);
    }
    let edition = format!("{:x}", hash.finalize());
    let mut warnings = vec![];
    if prior.as_ref().is_some_and(|p| p.edition != edition) {
        warnings.push(format!(
            "{} changed during this pass. Recheck earlier rows in the next pass.",
            s.label()
        ));
    }
    let start = prior.map_or(0, |p| eligible.partition_point(|row| row.0 <= p.after));
    let end = (start + limit).min(eligible.len());
    let mut rows = vec![];
    for (_, trade, e) in &eligible[start..end] {
        let mut r = record(s, e, trade);
        let v = r.provenance.as_mut().expect("registry metadata");
        v["edition"] = json!(edition);
        v["locationBasis"] = json!("registered_address");
        if s == Source::Ny {
            v["operatorBasis"] = json!("listed_employer");
            v["verifiedTrade"] = json!(false);
            r.identity_confidence = Some("medium".into());
            r.reason=format!("Business listed for active master plumber license {}. Confirm the operator and office separately.",e.id);
        }
        if e.phone.as_ref().is_some_and(|p| disputed.contains(p)) {
            v["phoneIndependent"] = json!(false);
            v["phoneConflict"] = json!(true);
            r.business_phone = None;
        }
        rows.push(((*trade).clone(), r));
    }
    let next_cursor = if end < eligible.len() {
        Some(serde_json::to_string(&Cursor {
            scope,
            edition,
            after: eligible[end - 1].0.clone(),
        })?)
    } else {
        None
    };
    Ok(Batch {
        rows,
        next_cursor,
        bytes: 0,
        warnings,
        area: format!("{} · {end}/{} registrations", s.state(), eligible.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ccb_dual_classification_has_one_vote_and_retains_both_classes() {
        let csv="license_number,license_type,lic_exp_date,full_name,address,city,state,zip_code,phone_number\n10001,RSC,09/12/2099,Example Plumbing LLC,21 TEST AVE,Salem,OR,97301,5035550201\n10001,CGC1,09/12/2099,Example Plumbing LLC,21 TEST AVE,Salem,OR,97301,5035550201";
        for (body, agrees) in [
            (csv.to_owned(), true),
            (csv.replacen("5035550201", "5035550202", 1), false),
        ] {
            let index = parse(Source::Or, body.as_bytes()).unwrap();
            let batch = page(
                &index,
                Source::Or,
                "United States",
                &["plumber".into()],
                None,
                192,
            )
            .unwrap();
            assert_eq!(batch.rows.len(), 1);
            let r = &batch.rows[0].1;
            assert_eq!(
                r.provenance.as_ref().unwrap()["classification"],
                "CGC1, RSC"
            );
            assert_eq!(r.business_phone.is_some(), agrees);
        }
    }

    #[test]
    #[ignore = "set PROSPECTOR_OR_EDITION to an offline CCB CSV"]
    fn replay_ccb_edition() {
        let body = std::fs::read(std::env::var_os("PROSPECTOR_OR_EDITION").unwrap()).unwrap();
        let index = parse(Source::Or, &body).unwrap();
        let mut after = None;
        let mut seen = std::collections::HashSet::new();
        let mut multi = 0;
        loop {
            let batch = page(
                &index,
                Source::Or,
                "United States",
                &["plumber".into(), "hvac".into()],
                after,
                192,
            )
            .unwrap();
            for (_, r) in batch.rows {
                let p = r.provenance.unwrap();
                assert_eq!(p["verifiedTrade"], false);
                multi += usize::from(p["classification"].as_str().unwrap().contains(", "));
                assert!(seen.insert((r.external_id, r.company_name, r.location)));
            }
            let Some(cursor) = batch.next_cursor else {
                break;
            };
            after = Some(serde_json::from_str(&cursor).unwrap());
        }
        assert_eq!(seen.len(), index.values().map(Vec::len).sum::<usize>());
        eprintln!(
            "Oregon registrations {} with multiple classes {multi}",
            seen.len()
        );
    }
    #[test]
    fn local_scope_cursor_and_disputed_switchboard() {
        let trades = vec!["plumber".to_owned()];
        assert!(supports(Source::Ny, "United States", &trades));
        assert!(!supports(Source::Ny, "Salem, OR", &trades));
        assert!(!supports(Source::Ny, "New York", &["hvac".to_owned()]));
        let data=b"license_number,license_type,lic_exp_date,full_name,address,city,state,zip_code,phone_number\n10001,CGC1,09/12/2099,Example Plumbing LLC,21 TEST AVE,Salem,OR,97301,5035550201\n10002,CGC1,09/12/2099,Other Plumbing LLC,31 TEST AVE,Eugene,OR,97401,5035550201";
        let index = parse(Source::Or, data).unwrap();
        let first = page(&index, Source::Or, "United States", &trades, None, 1).unwrap();
        let cursor =
            || serde_json::from_str::<Cursor>(first.next_cursor.as_ref().unwrap()).unwrap();
        let second = page(
            &index,
            Source::Or,
            "United States",
            &trades,
            Some(cursor()),
            1,
        )
        .unwrap();
        assert!(second.next_cursor.is_none());
        assert_ne!(first.rows[0].1.external_id, second.rows[0].1.external_id);
        assert!(page(&index, Source::Or, "Salem, OR", &trades, Some(cursor()), 1).is_err());
        let local = page(&index, Source::Or, "Salem, OR", &trades, None, 2).unwrap();
        assert_eq!(local.rows.len(), 1);
        assert!(local.rows[0].1.business_phone.is_none());
        let provenance = local.rows[0].1.provenance.as_ref().unwrap();
        assert_eq!(provenance["verifiedTrade"], false);
        assert_eq!(provenance["phoneConflict"], true);
    }
}
