use super::{
    tests::{brief_with, independent_publications, package},
    *,
};
use crate::models::Evidence;

#[test]
fn shared_line_needs_explicit_local_publication() {
    let mut p = package();
    p.account.location = Some("Newark, NJ, United States".into());
    p.evidence[0].excerpt = "Office phone 212-555-0100".into();
    for (id, place) in [("away", "Trenton, NJ 08608"), ("here", "Newark, NJ 07102")] {
        p.evidence.push(Evidence {
            id: id.into(),
            source_kind: "contact_record".into(),
            excerpt: format!("{place} Office 212-555-0100"),
            ..p.evidence[0].clone()
        });
    }
    assert!(has_business_contact(&p));
    p.evidence[2].quality_flags.push("retired".into());
    assert!(!has_business_contact(&p));
}

#[test]
fn other_publisher_paths_cannot_substitute_for_independence() {
    let (mut p, _) = independent_publications();
    p.evidence[1].source_url = "https://reports.board.example/independent".into();
    assert!(!has_business_contact(&p));
}

#[test]
fn extension_is_part_of_the_offered_route() {
    let mut p = package();
    p.evidence[0].excerpt = "Phone: 212-555-0100 ext 4".into();
    assert!(!has_business_contact(&p));
    p.contacts[0].value.push_str(";ext=4");
    assert!(has_business_contact(&p));
}

#[test]
fn locality_is_not_a_brand_or_an_office_in_another_town() {
    let mut p = package();
    p.account.name = "Plumbers in Newark".into();
    p.account.location = Some("Newark, NJ, United States".into());
    p.evidence[0].title = p.account.name.clone();
    p.evidence.push(Evidence {
        id: "map".into(),
        source_kind: "overture_places_record".into(),
        ..p.evidence[0].clone()
    });
    assert!(!verified_site(&p));
    p.account.name = "United Plumbing".into();
    p.evidence[0].title = "United Plumbing of Newark".into();
    assert!(verified_site(&p));
    p.account.name = "Acme Plumbing".into();
    p.evidence[0].title = "Acme Plumbing | Plumbing in Trenton, NJ".into();
    p.evidence[0].excerpt =
        "Our office is at 10 Pine Road, Trenton, NJ 08608. Office: 212-555-0100".into();
    assert!(!verified_site(&p));
    p.evidence[0].excerpt =
        "Acme Plumbing, 10 Main St, Newark, NJ 07102. Office: 212-555-0100".into();
    assert!(verified_site(&p));
    p.evidence[0]
        .excerpt
        .push_str(" We have permanently closed our business.");
    assert!(!verified_site(&p));
}

#[test]
fn weak_fit_and_duplicate_meanings_cannot_qualify() {
    for (rule, quote) in [
        ("after_hours","After turning the water off, arranging emergency plumbing repairs is your highest priority."),
        ("appointment","After she called me back, she scheduled an appointment for service."),
        ("call_first","When you call us, you are working with a caring local plumber."),
        ("intake_hiring","Tell us about your needs when you call our dispatch team."),
    ] {
        let focus=crate::signals::template(rule).unwrap();
        let needles=focus.keywords.iter().map(|s|s.to_string()).collect::<Vec<_>>();
        assert!(supporting_statement(rule,&needles,quote,&Text::new(quote)).is_none(),"{quote}");
    }
}

#[test]
fn size_reports_the_range_without_guessing() {
    let mut p = package();
    let mut brief = brief_with(vec![], &[], "United States");
    brief.query = "I sell to small businesses".into();
    p.evidence[0].excerpt = "Our company employs 35–70 employees.".into();
    let d = assess_for_search(&p, &brief);
    let f = d
        .features
        .iter()
        .find(|f| f.rule_id == "company_size")
        .unwrap();
    assert_eq!(f.value, "unknown");
    assert!(f.label.contains("35") && f.label.contains("70") && f.evidence_ids == ["e"]);
    p.evidence[0].excerpt = "Our company employs 51–90 employees.".into();
    assert_eq!(assess_for_search(&p, &brief).state, "rejected");
}

#[tokio::test]
async fn literary_invitation_cannot_transfer_across_people_or_outlive_a_policy() {
    let brief = crate::local_model::interpret_search_brief(
        "I am a screenwriter with a pilot script looking for literary representation",
        None,
        "United States",
        10,
        None,
    )
    .await
    .unwrap();
    let mut p=crate::eval_fixtures::package_for(&crate::eval_fixtures::Site{
        name:"Oak Literary", location:"United States",
        record:("wikidata_record","Literary agency in the United States."),
        relevant:true, pages:&[("/submissions","Oak Literary","We represent screenwriters and television writers.\nWe are accepting query letters for original pilot scripts. Send queries to queries@oakliterary.example.")],
    }, &brief);
    let i = p
        .evidence
        .iter()
        .position(|r| r.source_kind == "tv_policy")
        .unwrap();
    let policy = p.evidence[i].clone();
    let decision = |p: &ProspectPackage| assess_for_search(p, &brief);
    assert_eq!(
        decision(&p).state,
        "qualified",
        "{:?}",
        decision(&p).rejection_reasons
    );
    for extra in [
        "Submissions are currently closed.",
        "Horror only.",
        "Queries from Canadian residents only.",
        "By referral only.",
    ] {
        p.evidence[i].excerpt = format!("{}\n{extra}", policy.excerpt);
        assert_ne!(decision(&p).state, "qualified", "{extra}");
    }
    p.evidence[i] = policy.clone();
    p.evidence[i].retrieved_at =
        crate::dates::stamp(time::OffsetDateTime::now_utc() - time::Duration::days(8));
    assert_ne!(decision(&p).state, "qualified");
    p.evidence[i] = policy;
    assert_eq!(decision(&p).state, "qualified");
    p.evidence[i].excerpt="Anna Beck accepts query letters for pilot scripts.\nSend queries to queries@oakliterary.example.".into();
    assert_ne!(
        decision(&p).state,
        "qualified",
        "a different recipient needs independent permission"
    );
    p.evidence[i].excerpt =
        "Anna Beck accepts query letters for pilot scripts at anna@oakliterary.example.".into();
    p.contacts[0].value = "anna@oakliterary.example".into();
    for row in &mut p.evidence {
        row.excerpt = row
            .excerpt
            .replace("queries@oakliterary.example", "anna@oakliterary.example");
    }
    assert_eq!(
        decision(&p).state,
        "qualified",
        "{:?}",
        decision(&p).rejection_reasons
    );
    p.evidence[i].excerpt = p.evidence[i].excerpt.replace("Anna Beck", "Other Agent");
    assert_ne!(decision(&p).state, "qualified");
}

#[test]
fn opposing_context_does_not_add_fit_points() {
    let mut p = package();
    let mut brief = brief_with(vec![], &[], "United States");
    brief.positive_signals = crate::signals::default_focus();
    p.evidence[0].excerpt="Our answering service handles every call. Call us for 24 hour emergency plumbing repairs. Our plumbers are available for emergency service.".into();
    let d = assess_for_search(&p, &brief);
    assert!(d.features.iter().any(|f| f.rule_id == "existing_intake"
        && f.points_awarded == 0
        && f.label.ends_with('?')));
    assert_ne!(d.state, "qualified");
}
