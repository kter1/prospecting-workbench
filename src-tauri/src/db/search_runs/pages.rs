//! Counts and page IDs in SQLite. Only visible rows load assessment JSON.
use super::*;

pub(super) const PENDING: &str = "ra.state IN ('discovered','screening','researching')";
pub(super) const ELIGIBLE:&str="ra.state='qualified' AND ra.assessment_ok=1 AND ra.evidence_confidence IN ('medium','high') AND ra.score >= ?2";
const SIGNAL: &str =
    "json_extract(f.value,'$.component')='signal' AND json_array_length(f.value,'$.evidenceIds')>0";

pub(super) fn hidden_expr(c: &Connection) -> AppResult<String> {
    let shared = if crate::projects::attached(c)?
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM shared.contact_flags WHERE blocked=1)",
            [],
            |r| r.get::<_, bool>(0),
        )? {
        let keys = crate::projects::restriction_keys(c)?;
        format!(" OR EXISTS(SELECT 1 FROM shared.contact_flags sf WHERE sf.blocked=1 AND sf.identity IN ({keys})
            AND (sf.project!=(SELECT id FROM current_project) OR sf.account!=a.id))")
    } else {
        String::new()
    };
    // A new project usually has no holds. In that case there is no
    // reason to visit every company row to compute a page of totals.
    let holds = if crate::reviews::has_holds(c)? {
        " OR EXISTS(SELECT 1 FROM review_holds h WHERE h.search_run_id=ra.search_run_id AND h.account_id=ra.account_id)"
    } else {
        ""
    };
    if holds.is_empty() && shared.is_empty() && !c.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE trashed_at IS NOT NULL OR status='suppressed') OR EXISTS(SELECT 1 FROM suppressions) OR EXISTS(SELECT 1 FROM prospect_notes WHERE decision='pass')",[],|r|r.get::<_,bool>(0))?{
        return Ok("0".into());
    }
    Ok(format!("(a.trashed_at IS NOT NULL OR a.status='suppressed'
        OR EXISTS(SELECT 1 FROM suppressions s WHERE s.account_id=a.id)
        OR EXISTS(SELECT 1 FROM prospect_notes n WHERE n.account_id=a.id AND n.decision='pass') {shared}{holds})"))
}

/// Eligibility excludes display limits. Callers must also validate the
/// underlying evidence and freshness before preparing any communication.
pub fn is_search_eligible(c: &Connection, run: &str, account: &str) -> AppResult<bool> {
    let threshold:i64=c.query_row("SELECT COALESCE(json_extract(b.json,'$.qualificationThreshold'),70) FROM search_runs r LEFT JOIN search_briefs b ON b.id=r.brief_id WHERE r.id=?1",[run],|r|r.get(0))?;
    let sql=format!("SELECT EXISTS(SELECT 1 FROM search_run_accounts ra JOIN accounts a ON a.id=ra.account_id WHERE ra.search_run_id=?1 AND ra.account_id=?3 AND {ELIGIBLE} AND NOT {})",hidden_expr(c)?);
    Ok(c.query_row(&sql, params![run, threshold, account], |r| r.get(0))?)
}

pub fn get_search_overview(c: &Connection, run: &str) -> AppResult<SearchRun> {
    let large: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1 AND related=1)
        OR EXISTS(SELECT 1 FROM search_run_accounts WHERE search_run_id=?1 LIMIT 1 OFFSET 60)",
        [run],
        |r| r.get(0),
    )?;
    if !large {
        return get_search_run(c, run);
    }
    get_search_page(
        c,
        run,
        &SearchPageRequest {
            audience: "original".into(),
            view: "shortlist".into(),
            filter: String::new(),
            focus: "all".into(),
            order: "rank".into(),
            offset: 0,
            limit: 50,
        },
    )
}

pub fn get_search_page(
    c: &Connection,
    run: &str,
    request: &SearchPageRequest,
) -> AppResult<SearchRun> {
    if c.is_autocommit() {
        let tx = c.unchecked_transaction()?;
        let result = read_run(&tx, run, Some(request))?;
        tx.commit()?;
        Ok(result)
    } else {
        read_run(c, run, Some(request))
    }
}

fn counts(
    c: &Connection,
    run: &str,
    threshold: i64,
    hidden: &str,
) -> AppResult<[AudienceCounts; 2]> {
    let account_join = if hidden == "0" {
        ""
    } else {
        "JOIN accounts a ON a.id=ra.account_id"
    };
    let sql=format!("WITH snapshot AS MATERIALIZED (
         SELECT ra.related,ra.state,ra.result_tier,{PENDING} pending,{ELIGIBLE} eligible, {hidden} blocked
         FROM search_run_accounts ra {account_join} WHERE ra.search_run_id=?1)
         SELECT related,count(*),sum(NOT pending),sum(ifnull(eligible,0) AND NOT blocked),
            sum(result_tier='strong' AND NOT pending AND NOT blocked),
            sum(pending AND NOT blocked),sum(result_tier='near_match' AND NOT pending AND NOT blocked),
            sum(blocked OR (result_tier='excluded' AND NOT pending)),
            sum(state='failed') FROM snapshot GROUP BY related");
    let mut stmt = c.prepare_cached(&sql)?;
    let mut rows = stmt.query(params![run, threshold])?;
    let mut both: [AudienceCounts; 2] = Default::default();
    while let Some(r) = rows.next()? {
        both[usize::from(r.get::<_, bool>(0)?)] = AudienceCounts {
            discovered: r.get(1)?,
            checked: r.get(2)?,
            qualified: r.get(3)?,
            shortlist: r.get(4)?,
            checking: r.get(5)?,
            watchlist: r.get(6)?,
            excluded: r.get(7)?,
            failed: r.get(8)?,
            ..Default::default()
        };
    }
    let operators = crate::reviews::operator_table(c)?;
    let mut info=c.prepare_cached(&format!("SELECT ra.related,
       COUNT(DISTINCT CASE WHEN d.state='confirmed' THEN d.operator_id END),
       COUNT(DISTINCT CASE WHEN d.state='provisional' THEN d.operator_id END),
       SUM(CASE WHEN ra.matched_features_json LIKE '%tv_%' THEN EXISTS(SELECT 1 FROM json_each(ra.matched_features_json) f WHERE json_extract(f.value,'$.ruleId') IN ('tv_queries','tv_format','tv_related_policy') AND json_array_length(f.value,'$.evidenceIds')>0) ELSE 0 END),
       COUNT(*)
       FROM search_run_accounts ra LEFT JOIN {operators} d ON d.account_id=ra.account_id AND d.search_run_id=ra.search_run_id
       WHERE ra.search_run_id=?1 GROUP BY ra.related"))?;
    let mut rows = info.query([run])?;
    while let Some(r) = rows.next()? {
        let counts = &mut both[usize::from(r.get::<_, bool>(0)?)];
        counts.confirmed = r.get(1)?;
        counts.provisional = r.get(2)?;
        counts.policies = r.get(3)?;
        counts.locations = r.get(4)?;
    }
    Ok(both)
}

pub(super) fn select_page(
    c: &Connection,
    run: &str,
    brief: Option<&str>,
    request: &SearchPageRequest,
) -> AppResult<(SearchPage, Vec<String>)> {
    let threshold = brief
        .map(|id| get_search_brief(c, id))
        .transpose()?
        .map_or(70, |b| b.qualification_threshold);
    let related = match request.audience.as_str() {
        "original" => false,
        "related" => true,
        _ => return Err(AppError::Message("Unknown search audience.".into())),
    };
    let hidden = hidden_expr(c)?;
    let [original, related_counts] = counts(c, run, threshold, &hidden)?;
    let mut clauses = vec!["ra.search_run_id=?1 AND ra.related=?3".to_owned()];
    let visible = if related { &related_counts } else { &original };
    let (condition, unfiltered_total) = match request.view.as_str() {
        "all" => ("1".to_string(), visible.discovered),
        "checked" => (format!("NOT ({PENDING})"), visible.checked),
        "qualified" => (format!("{ELIGIBLE} AND NOT {hidden}"), visible.qualified),
        "shortlist" => (
            format!("ra.result_tier='strong' AND NOT ({PENDING}) AND NOT {hidden}"),
            visible.shortlist,
        ),
        "checking" => (format!("{PENDING} AND NOT {hidden}"), visible.checking),
        "watchlist" => (
            format!("ra.result_tier='near_match' AND NOT ({PENDING}) AND NOT {hidden}"),
            visible.watchlist,
        ),
        "excluded" => (
            format!("({hidden} OR (ra.result_tier='excluded' AND NOT ({PENDING})))"),
            visible.excluded,
        ),
        _ => return Err(AppError::Message("Unknown search view.".into())),
    };
    clauses.push(condition);
    let mut args: Vec<rusqlite::types::Value> = vec![
        run.to_owned().into(),
        threshold.into(),
        i64::from(related).into(),
    ];
    let watch = format!("(ra.result_tier='near_match' AND NOT ({PENDING}) AND NOT {hidden})");
    let policies="EXISTS(SELECT 1 FROM json_each(ra.matched_features_json) f WHERE json_extract(f.value,'$.ruleId') IN ('tv_queries','tv_format','tv_related_policy') AND json_array_length(f.value,'$.evidenceIds')>0)";
    let extra = match request.focus.as_str() {
        "" | "all" => None,
        "qualified" => Some(format!("{watch} AND {ELIGIBLE}")),
        "gaps" => Some(format!("{watch} AND NOT ({ELIGIBLE})")),
        "policies" => Some(format!("{watch} AND {policies}")),
        "saved" => Some("(a.saved_at IS NOT NULL OR a.favorited_at IS NOT NULL)".to_owned()),
        "retry" => Some("ra.state='failed'".to_owned()),
        "website" => Some("a.website_url IS NOT NULL".to_owned()),
        name if name.starts_with("signal:") => {
            args.push(name[7..].to_owned().into());
            Some(format!("EXISTS(SELECT 1 FROM json_each(ra.matched_features_json) f WHERE {SIGNAL} AND json_extract(f.value,'$.ruleId')=?{})",args.len()))
        }
        _ => return Err(AppError::Message("Unknown evidence filter.".into())),
    };
    if let Some(extra) = extra {
        clauses.push(extra);
    }
    if request.filter.chars().count() > 512 || request.filter.split_whitespace().count() > 24 {
        return Err(AppError::Message(
            "Use up to 24 search terms and 512 characters.".into(),
        ));
    }
    for word in request.filter.split_whitespace() {
        args.push(word.to_lowercase().into());
        let pos = args.len();
        clauses.push(format!("(instr(lower(a.name||' '||ifnull(a.domain,'')||' '||ifnull(a.location,'')||' '||ifnull(a.industry,'')||' '||ra.discovery_source),?{pos})>0 OR EXISTS (
             SELECT 1 FROM json_each(ra.matched_features_json) f WHERE {SIGNAL} AND json_extract(f.value,'$.ruleId')<>'tv_route' AND instr(lower(json_extract(f.value,'$.label')),?{pos})>0))"));
    }
    let order = match request.order.as_str() {
        "name" => "a.name COLLATE NOCASE,".to_owned(),
        "evidence" => format!(
            "(SELECT count(*) FROM json_each(ra.matched_features_json) f WHERE {SIGNAL}) DESC,"
        ),
        _ => String::new(),
    };
    // Filter offices before grouping. A search for a branch must open that
    // branch even if another location ordinarily represents the operator.
    let operators = crate::reviews::operator_table(c)?;
    let grouped = !matches!(request.view.as_str(),"shortlist"|"qualified") && c.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {operators} WHERE search_run_id=?1 AND operator_id<>account_id
        GROUP BY operator_id HAVING count(*)>1)"),[run],|r|r.get::<_,bool>(0))?;
    let group_join = if grouped {
        format!("LEFT JOIN {operators} d ON d.account_id=ra.account_id AND d.search_run_id=ra.search_run_id")
    } else {
        String::new()
    };
    let where_sql = format!(
        "FROM search_run_accounts ra JOIN accounts a ON a.id=ra.account_id {group_join} WHERE {}",
        clauses.join(" AND ")
    );
    let total: i64 = if grouped {
        c.query_row(
            &format!("SELECT count(DISTINCT coalesce(d.operator_id,ra.account_id)) {where_sql}"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get(0),
        )?
    } else if request.filter.trim().is_empty() && matches!(request.focus.as_str(), "" | "all") {
        unfiltered_total
    } else {
        c.query_row(
            &format!("SELECT count(*) {where_sql}"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get(0),
        )?
    };
    let limit = request.limit.clamp(1, 100);
    let offset = request
        .offset
        .clamp(0, ((total - 1).max(0) / limit) * limit);
    args.push(limit.into());
    args.push(offset.into());
    let ordering=format!("{order} CASE WHEN ra.result_tier='strong' THEN 0 WHEN {PENDING} THEN 1 WHEN ra.result_tier='near_match' THEN 2 ELSE 3 END,
       CASE WHEN ra.result_tier='near_match' THEN CASE WHEN {ELIGIBLE} THEN 0 WHEN {policies} THEN 1 ELSE 2 END ELSE 0 END,
       ra.score DESC,ra.created_at,ra.account_id");
    let statement = if grouped {
        format!("SELECT account_id FROM (SELECT ra.account_id,
          row_number() OVER (PARTITION BY coalesce(d.operator_id,ra.account_id) ORDER BY {ordering}) representative,
          row_number() OVER (ORDER BY {ordering}) position {where_sql})
          WHERE representative=1 ORDER BY position LIMIT ? OFFSET ?")
    } else {
        format!("SELECT ra.account_id {where_sql} ORDER BY {ordering} LIMIT ? OFFSET ?")
    };
    let mut stmt = c.prepare_cached(&statement)?;
    let ids = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((
        SearchPage {
            total,
            limit,
            offset,
            original,
            related: related_counts,
        },
        ids,
    ))
}
