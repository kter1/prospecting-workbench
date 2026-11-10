//! The sales play and offer profile the user has approved.

use super::*;

pub fn save_sales_play(connection: &Connection, mut play: SalesPlay) -> AppResult<SalesPlay> {
    if play.id != "active" {
        return Err(AppError::Message(
            "Only one active sales play is supported.".into(),
        ));
    }
    if play.approved
        && [&play.name, &play.offer]
            .iter()
            .any(|value| value.trim().is_empty())
    {
        return Err(AppError::Message(
            "An approved play requires a name and product description.".into(),
        ));
    }
    let timestamp = now();
    play.updated_at = Some(timestamp.clone());
    let json = serde_json::to_string(&play)?;
    connection.execute(
        "INSERT INTO sales_play(id,json,updated_at) VALUES('active',?1,?2)
         ON CONFLICT(id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
        params![json, timestamp],
    )?;
    save_offer_profile(connection, OfferProfile::from(&play))?;
    Ok(play)
}

pub fn load_sales_play(connection: &Connection) -> AppResult<Option<SalesPlay>> {
    let json: Option<String> = connection
        .query_row("SELECT json FROM sales_play WHERE id='active'", [], |row| {
            row.get(0)
        })
        .optional()?;
    json.map(|value| serde_json::from_str(&value).map_err(AppError::from))
        .transpose()
}

pub fn save_offer_profile(
    connection: &Connection,
    mut profile: OfferProfile,
) -> AppResult<OfferProfile> {
    if profile.id != "active" {
        return Err(AppError::Message(
            "Only one active offer profile is supported.".into(),
        ));
    }
    let timestamp = now();
    profile.updated_at = Some(timestamp.clone());
    connection.execute(
        "INSERT INTO offer_profile(id,json,updated_at) VALUES('active',?1,?2)
         ON CONFLICT(id) DO UPDATE SET json=excluded.json,updated_at=excluded.updated_at",
        params![serde_json::to_string(&profile)?, timestamp],
    )?;
    Ok(profile)
}

pub fn load_offer_profile(connection: &Connection) -> AppResult<Option<OfferProfile>> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM offer_profile WHERE id='active'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    json.map(|value| serde_json::from_str(&value).map_err(AppError::from))
        .transpose()
}

pub fn require_approved_play(connection: &Connection) -> AppResult<SalesPlay> {
    load_sales_play(connection)?
        .filter(|play| play.approved)
        .ok_or_else(|| AppError::Message("Complete the offer setup before this action.".into()))
}
