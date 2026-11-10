//! Accounts: the library of companies, how they are imported, and their outcomes.

use super::*;

pub(super) fn account_from_row(row: &Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        name: row.get(1)?,
        domain: row.get(2)?,
        website_url: row.get(3)?,
        industry: row.get(4)?,
        employee_band: row.get(5)?,
        location: row.get(6)?,
        status: row.get(7)?,
        score: row.get(8)?,
        score_label: row.get(9)?,
        researched_at: row.get(10)?,
        created_at: row.get(11)?,
        saved_at: row.get(12)?,
        favorited_at: row.get(13)?,
        trashed_at: row.get(14)?,
    })
}

pub(super) const ACCOUNT_COLUMNS: &str = "id,name,domain,website_url,industry,employee_band,location,status,score,score_label,researched_at,created_at,saved_at,favorited_at,trashed_at";

pub fn list_accounts(connection: &Connection) -> AppResult<Vec<Account>> {
    // The latest run score is resolved in one correlated subquery. Fetching it
    // per account was an N+1: every row ran its own search_run_accounts join,
    // and bootstrap_app called this twice. The SQL ORDER BY was also wasted,
    // since the scores it sorted on were then overwritten and re-sorted.
    let sql = format!(
        "SELECT {ACCOUNT_COLUMNS},
           (SELECT ra.score FROM search_run_accounts ra
              JOIN search_runs r ON r.id=ra.search_run_id
             WHERE ra.account_id=accounts.id AND ra.score IS NOT NULL
             ORDER BY r.started_at DESC LIMIT 1) AS latest_run_score
         FROM accounts"
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map([], |row| {
        let mut account = account_from_row(row)?;
        if let Some(score) = row.get::<_, Option<i64>>(15)? {
            account.score = Some(score);
            account.score_label = Some(score_label(score).into());
        }
        Ok(account)
    })?;
    let mut accounts = rows.collect::<Result<Vec<_>, _>>()?;
    accounts.sort_by(|left, right| {
        right
            .score
            .unwrap_or(-1)
            .cmp(&left.score.unwrap_or(-1))
            .then_with(|| right.created_at.cmp(&left.created_at))
    });
    Ok(accounts)
}

pub fn get_account(connection: &Connection, account_id: &str) -> AppResult<Account> {
    let sql = format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE id=?1");
    let mut account = connection
        .query_row(&sql, params![account_id], account_from_row)
        .optional()?
        .ok_or_else(|| AppError::Message("Account not found.".into()))?;
    apply_latest_run_score(connection, &mut account)?;
    Ok(account)
}

pub(super) fn apply_latest_run_score(
    connection: &Connection,
    account: &mut Account,
) -> AppResult<()> {
    if let Some(score) = connection.query_row(
        "SELECT ra.score FROM search_run_accounts ra JOIN search_runs r ON r.id=ra.search_run_id WHERE ra.account_id=?1 AND ra.score IS NOT NULL ORDER BY r.started_at DESC LIMIT 1",
        params![account.id],
        |row| row.get::<_, i64>(0),
    ).optional()? {
        account.score = Some(score);
        account.score_label = Some(score_label(score).into());
    }
    Ok(())
}

pub fn apply_library_action(
    connection: &mut Connection,
    account_ids: &[String],
    action: &str,
) -> AppResult<Vec<Account>> {
    if account_ids.is_empty() {
        return Err(AppError::Message("Select at least one prospect.".into()));
    }
    if !matches!(
        action,
        "save" | "unsave" | "favorite" | "unfavorite" | "trash" | "restore"
    ) {
        return Err(AppError::Message("Unknown prospect-library action.".into()));
    }
    let transaction = connection.transaction()?;
    let timestamp = now();
    for account_id in account_ids {
        let changed = match action {
            "save" => transaction.execute(
                "UPDATE accounts SET saved_at=COALESCE(saved_at,?2),updated_at=?2 WHERE id=?1 AND trashed_at IS NULL",
                params![account_id, timestamp],
            )?,
            "unsave" => transaction.execute(
                "UPDATE accounts SET saved_at=NULL,favorited_at=NULL,updated_at=?2 WHERE id=?1 AND trashed_at IS NULL",
                params![account_id, timestamp],
            )?,
            "favorite" => transaction.execute(
                "UPDATE accounts SET saved_at=COALESCE(saved_at,?2),favorited_at=COALESCE(favorited_at,?2),updated_at=?2 WHERE id=?1 AND trashed_at IS NULL",
                params![account_id, timestamp],
            )?,
            "unfavorite" => transaction.execute(
                "UPDATE accounts SET favorited_at=NULL,updated_at=?2 WHERE id=?1 AND trashed_at IS NULL",
                params![account_id, timestamp],
            )?,
            "trash" => transaction.execute(
                "UPDATE accounts SET trashed_at=COALESCE(trashed_at,?2),updated_at=?2 WHERE id=?1",
                params![account_id, timestamp],
            )?,
            "restore" => transaction.execute(
                "UPDATE accounts SET trashed_at=NULL,updated_at=?2 WHERE id=?1 AND trashed_at IS NOT NULL",
                params![account_id, timestamp],
            )?,
            _ => 0,
        };
        if changed == 0 && !matches!(action, "save" | "favorite" | "unsave" | "unfavorite") {
            return Err(AppError::Message(format!(
                "Prospect {account_id} could not be updated for action {action}."
            )));
        }
    }
    transaction.commit()?;
    list_accounts(connection)
}

pub fn permanently_delete_accounts(
    connection: &mut Connection,
    account_ids: &[String],
) -> AppResult<Vec<Account>> {
    if account_ids.is_empty() {
        return Err(AppError::Message(
            "Select at least one trashed prospect.".into(),
        ));
    }
    let transaction = connection.transaction()?;
    let mut affected_runs = std::collections::HashSet::new();
    for account_id in account_ids {
        let trashed: bool = transaction
            .query_row(
                "SELECT trashed_at IS NOT NULL FROM accounts WHERE id=?1",
                params![account_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| AppError::Message("Prospect not found.".into()))?;
        if !trashed {
            return Err(AppError::Message(
                "Permanent deletion is restricted to prospects in Trash.".into(),
            ));
        }
        let mut statement = transaction
            .prepare("SELECT search_run_id FROM search_run_accounts WHERE account_id=?1")?;
        let rows = statement.query_map(params![account_id], |row| row.get::<_, String>(0))?;
        affected_runs.extend(rows.collect::<Result<Vec<_>, _>>()?);
        drop(statement);
        transaction.execute("DELETE FROM accounts WHERE id=?1", params![account_id])?;
    }
    for run_id in affected_runs {
        transaction.execute(
            "UPDATE search_runs SET candidate_count=(SELECT count(*) FROM search_run_accounts WHERE search_run_id=?1),strong_count=(SELECT count(*) FROM search_run_accounts WHERE search_run_id=?1 AND result_tier='strong'),near_match_count=(SELECT count(*) FROM search_run_accounts WHERE search_run_id=?1 AND result_tier='near_match') WHERE id=?1",
            params![run_id],
        )?;
    }
    transaction.commit()?;
    list_accounts(connection)
}

pub fn import_accounts(
    connection: &mut Connection,
    seeds: Vec<AccountSeed>,
) -> AppResult<Vec<Account>> {
    if seeds.is_empty() {
        return Err(AppError::Message(
            "No valid account seeds were provided.".into(),
        ));
    }
    let transaction = connection.transaction()?;
    for seed in seeds {
        import_seed(&transaction, seed)?;
    }
    transaction.commit()?;
    list_accounts(connection)
}

pub(super) fn import_seed(transaction: &Transaction<'_>, seed: AccountSeed) -> AppResult<()> {
    let candidate_domain = seed
        .domain
        .as_deref()
        .and_then(normalize_domain)
        .or_else(|| seed.website_url.as_deref().and_then(normalize_domain));
    let is_public_index = candidate_domain.as_deref().is_some_and(|domain| {
        domain == "sec.gov"
            || domain.ends_with(".sec.gov")
            || domain == "usaspending.gov"
            || domain.ends_with(".usaspending.gov")
    });
    let domain = if is_public_index {
        None
    } else {
        candidate_domain
    };
    let supplied_url = seed.website_url.as_deref().and_then(normalize_public_url);
    let website_url = if is_public_index {
        None
    } else if supplied_url.as_deref().and_then(normalize_domain) == domain {
        supplied_url
    } else {
        domain.as_ref().map(|item| format!("https://{item}"))
    };
    let name = seed
        .company_name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() || (domain.is_none() && seed.website_url.is_none()) {
        return Err(AppError::Message(
            "Each seed needs a company name plus a valid public domain or URL.".into(),
        ));
    }
    let existing_id: Option<String> = if let Some(item) = domain.as_ref() {
        transaction
            .query_row(
                "SELECT id FROM accounts WHERE domain=?1",
                params![item],
                |row| row.get(0),
            )
            .optional()
    } else {
        transaction
            .query_row(
                "SELECT id FROM accounts WHERE domain IS NULL AND name=?1 COLLATE NOCASE",
                params![name],
                |row| row.get(0),
            )
            .optional()
    }?;
    let account_id = existing_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let timestamp = now();
    transaction.execute(
        "INSERT INTO accounts(id,name,domain,website_url,status,created_at,updated_at,saved_at)
         VALUES(?1,?2,?3,?4,'new',?5,?5,?5)
         ON CONFLICT(domain) DO UPDATE SET
           name=CASE WHEN excluded.name='' THEN accounts.name ELSE excluded.name END,
           website_url=COALESCE(excluded.website_url,accounts.website_url),
           saved_at=COALESCE(accounts.saved_at,excluded.saved_at), updated_at=excluded.updated_at",
        params![account_id, name, domain, website_url, timestamp],
    )?;

    if is_public_index {
        if let Some(source_url) = seed.website_url.as_deref() {
            upsert_evidence(
                transaction,
                &account_id,
                source_url,
                if source_url.contains("sec.gov") {
                    "sec_record"
                } else {
                    "usaspending_record"
                },
                "Imported authoritative public record",
                &format!("The user selected the public record for {name} as an account seed."),
                "high",
            )?;
        }
    }

    let normalized_person_name = seed
        .person_name
        .as_deref()
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|name| !name.is_empty());
    let person_id = normalized_person_name.as_deref().map(|name| {
        let id = Uuid::new_v4().to_string();
        transaction.execute(
            "INSERT INTO people(id,account_id,name,title) VALUES(?1,?2,?3,?4)
             ON CONFLICT(account_id,name) DO UPDATE SET title=COALESCE(excluded.title,people.title)",
            params![id, account_id, name, seed.person_title],
        )?;
        let actual = transaction.query_row(
            "SELECT id FROM people WHERE account_id=?1 AND name=?2 COLLATE NOCASE",
            params![account_id, name],
            |row| row.get::<_, String>(0),
        )?;
        Ok::<String, rusqlite::Error>(actual)
    }).transpose()?;

    let imported = [
        seed.work_email
            .as_deref()
            .and_then(normalize_email)
            .map(|value| {
                let is_role = value.split('@').next().is_some_and(|local| {
                    matches!(local, "info" | "sales" | "hello" | "contact" | "support")
                });
                (value, if is_role { "role_email" } else { "work_email" })
            }),
        seed.business_phone
            .as_deref()
            .and_then(normalize_us_phone)
            .map(|value| {
                (
                    value,
                    if person_id.is_some() {
                        "work_direct"
                    } else {
                        "company_main"
                    },
                )
            }),
    ];
    for contact in imported.into_iter().flatten() {
        let source_url = format!("urn:user-import:{account_id}");
        let evidence_id = upsert_evidence(
            transaction,
            &account_id,
            &source_url,
            "user_import",
            "User-supplied seed data",
            &format!("Imported business contact: {}", contact.0),
            "medium",
        )?;
        transaction.execute(
            "INSERT OR IGNORE INTO contacts(id,account_id,person_id,kind,value,evidence_id,confidence)
             VALUES(?1,?2,?3,?4,?5,?6,'medium')",
            params![Uuid::new_v4().to_string(), account_id, person_id, contact.1, contact.0, evidence_id],
        )?;
    }
    Ok(())
}

pub fn set_outcome(connection: &Connection, account_id: &str, outcome: &str) -> AppResult<()> {
    let allowed = [
        "contacted",
        "replied",
        "meeting",
        "not_interested",
        "wrong_fit",
        "do_not_contact",
    ];
    if !allowed.contains(&outcome) {
        return Err(AppError::Message("Unknown outcome.".into()));
    }
    get_account(connection, account_id)?;
    connection.execute(
        "INSERT INTO outcomes(id,account_id,outcome,created_at) VALUES(?1,?2,?3,?4)",
        params![Uuid::new_v4().to_string(), account_id, outcome, now()],
    )?;
    if outcome == "do_not_contact" {
        set_suppression(connection, account_id, true)?;
    }
    Ok(())
}

pub fn set_suppression(
    connection: &Connection,
    account_id: &str,
    suppressed: bool,
) -> AppResult<()> {
    get_account(connection, account_id)?;
    if suppressed {
        connection.execute(
            "INSERT INTO suppressions(account_id,reason,created_at) VALUES(?1,'manual',?2)
             ON CONFLICT(account_id) DO NOTHING",
            params![account_id, now()],
        )?;
        connection.execute(
            "UPDATE accounts SET status='suppressed' WHERE id=?1",
            params![account_id],
        )?;
    } else {
        connection.execute(
            "DELETE FROM suppressions WHERE account_id=?1",
            params![account_id],
        )?;
        connection.execute("UPDATE accounts SET status=CASE WHEN researched_at IS NULL THEN 'new' ELSE 'researched' END WHERE id=?1", params![account_id])?;
    }
    Ok(())
}
