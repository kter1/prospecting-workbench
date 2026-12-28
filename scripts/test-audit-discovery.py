"""Offline audit checks against the application migrations and generated rows."""
import csv
from contextlib import closing
from datetime import datetime, timezone
from audit_snapshot import freeze, describe
from audit_review import route_result, route_key, recovery
from audit_holdout import compare
import json
from pathlib import Path
import runpy
import sqlite3
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
script = runpy.run_path(str(HERE / "audit-discovery.py"))
audit, validate = script["audit"], script["validate"]
NOW = datetime.now(timezone.utc)


def prepare(path, count=2000):
    db = sqlite3.connect(path)
    for migration in sorted((HERE.parent / "src-tauri/migrations").glob("*.sql")):
        if migration.name == "005_discovery.sql":
            # These columns were introduced by db/mod.rs between migrations.
            db.executescript("""
                ALTER TABLE accounts ADD COLUMN trashed_at TEXT;
                ALTER TABLE search_run_accounts ADD COLUMN assessment_ok INTEGER DEFAULT 1;
                ALTER TABLE search_run_accounts ADD COLUMN result_tier TEXT DEFAULT 'near_match';
                ALTER TABLE search_run_accounts ADD COLUMN rank INTEGER;
                ALTER TABLE evidence ADD COLUMN retired_at TEXT;
            """)
        db.executescript(migration.read_text())
    db.executescript("""
        INSERT INTO search_briefs VALUES('brief','test','{"qualificationThreshold":80}',1,'today');
        INSERT INTO search_runs(id,brief_id,query,status,result_limit,started_at)
            VALUES('run','brief','test','paused',10,'today');
    """)
    for i in range(1, count + 6):
        related = i > count
        name = "=Shop 1" if i == 1 else f"Shop {i}"
        state = "Oregon" if i % 3 == 0 else "California"
        trade = "HVAC" if i % 2 == 0 else "Plumbing services"
        website = f"https://shop{i}.example" if i % 5 else None
        domain = f"shop{i}.example" if website else None
        db.execute("""INSERT INTO accounts(id,name,domain,website_url,location,created_at,updated_at)
                   VALUES(?,?,?,?,?,'today','today')""",
                   (str(i), name, domain, website, f"City, {state}, United States"))
        db.execute("""INSERT INTO discovery_locations(account_id,source_name,source_url,name_key,phone)
                   VALUES(?,'registry','https://list.example',?,?)""",
                   (str(i), name, "1234567890" if i in (1, count + 1) else None))
        qualifies = i <= 62 or related
        features = [
            {"ruleId": f"contact{n}", "component": "signal", "pointsAwarded": 10,
             "evidenceIds": ["office"], "label": f"Signal {n}"} for n in range(2)
        ]
        if qualifies:
            db.execute("""INSERT INTO operator_decisions(search_run_id,account_id,operator_id,group_key,state,
                        reason,primary_contact_id,usable_json,updated_at)
                        VALUES ('run',?,?,?,'confirmed','review',?,?,?)""",
                       (str(i), f"operator{i}", f"key{i}", "phone" if i == 1 else None,
                        '{"phone":["office"]}' if i == 1 else '{}', NOW.isoformat()))
        db.execute("""INSERT INTO search_run_accounts(search_run_id,account_id,discovery_source,
                   discovery_reason,state,related,result_tier,score,matched_features_json,
                   evidence_confidence,created_at,updated_at)
                   VALUES('run',?,?,?,?,?,?,?,?,'high','today','today')""",
                   (str(i), "registry" if i % 7 else "map", trade,
                    "qualified" if qualifies else "researching", related,
                    "strong" if i <= 10 else "near_match", 79 if i == 62 else 90,
                    json.dumps(features if i == 1 else [])))
    db.executescript("""
        INSERT INTO prospect_notes(account_id,decision,updated_at) VALUES('61','pass','today');
        INSERT INTO evidence(id,account_id,source_url,source_kind,title,excerpt,retrieved_at,
                   content_hash,confidence,freshness)
            VALUES('office','1','https://shop1.example','company','home','Book here','today',
                   'hash','high','current');
        INSERT INTO contacts(id,account_id,kind,value,evidence_id,confidence)
            VALUES('phone','1','company_main','1234567890','office','high');
    """)
    db.execute("UPDATE evidence SET retrieved_at=?", (NOW.isoformat(),))
    db.commit()
    db.close()


def read_csv(path):
    with path.open(encoding="utf-8-sig", newline="") as file:
        return list(csv.DictReader(file))


def control_result(path, cohort, manifest):
    event = dict(run="run", event="snapshot", result="pass", status="complete")
    stamp = NOW.isoformat()
    original = describe(path, event, stamp)[0]
    event.update(original["counts"], shortlistIds=original["shortlist"])
    meta = describe(path, event, stamp)[0]
    path.with_suffix(".json").write_text(json.dumps(meta))
    row = dict(cohort=cohort, snapshot=path.name, snapshotSha256=meta["snapshotSha256"],
               binarySha256=manifest["binarySha256"], eligible=meta["counts"]["qualified"],
               shortlist=len(meta["shortlist"]))
    return row, meta


class AuditTests(unittest.TestCase):
    def test_source_overlap_requires_unchanged_payload_and_keeps_shared_memberships(self):
        from audit_snapshot import digest
        from audit_sources import compare_sources
        with tempfile.TemporaryDirectory() as folder:
            before = Path(folder) / "before.sqlite3"
            after = Path(folder) / "after.sqlite3"
            for path, value in ((before, "older"), (after, "newer")):
                prepare(path, 62)
                with closing(sqlite3.connect(path)) as db:
                    db.executemany("INSERT INTO business_observations VALUES(?,?,?,?,?,?)", [
                        ("1", "1", "registry", "1", "today", "{}"),
                        ("2", "1", "map", "2", "today", "{}"),
                        ("3", "2", "registry", "3", "today", json.dumps(value)),
                        ("4", "63", "map", "4", "today", "{}")])
                    db.commit()
                path.with_suffix(".json").write_text(json.dumps({"snapshotSha256": digest(path)}))
            report = compare_sources(before, after)
            self.assertEqual(report["identicalRecords"], 3)
            self.assertEqual(report["baselineOnly"], 1)
            self.assertEqual(report["candidateOnly"], 1)
            sources = report["candidate"]["sources"]
            self.assertEqual(sources["registry"]["overlap"], 1)
            self.assertEqual(sources["map"]["linked"], 1)
            self.assertEqual(sources["registry"]["withoutExclusive"]["candidates"], 61)
            self.assertEqual(sources["map"]["withoutExclusive"]["candidates"], 62)
            self.assertGreater(report["candidate"]["missingSourceLinks"], 0)
            self.assertNotIn("Shop 1", json.dumps(report))
            after.with_suffix(".json").write_text(json.dumps({"snapshotSha256": "a"*64}))
            with self.assertRaisesRegex(ValueError, "checksum"):
                compare_sources(before, after)

    def test_name_diagnostic_keeps_no_site_and_removes_both_collisions(self):
        screen = runpy.run_path(str(HERE / "audit-discovery.py"))["name_screen"]
        names = ["Coast Heating", "Coast Heating", "Brook Plumbing", "ABC Plumbing Supply",
                 "Water HVAC", "Unknown"]
        rows = [dict(id=i, name=n, location="US", state="rejected" if i == 4 else "discovered",
                     domain=None) for i, n in enumerate(names)]
        self.assertEqual(screen(rows, lambda key: key < 2), {
            "noSharedKeys": 4, "tradeNames": 1, "tradeNamesWithoutDomain": 1})

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.snapshot = self.root / "checkpoint.sqlite3"
        self.output = self.root / "checkpoint.audit"

    def test_reproducible_strata_and_distinct_reviews(self):
        prepare(self.snapshot)
        before = self.snapshot.read_bytes()
        metrics = audit(self.snapshot, self.output)
        self.assertEqual(metrics, audit(self.snapshot, self.root / "repeat"))
        self.assertEqual(before, self.snapshot.read_bytes())
        self.assertEqual(self.output.stat().st_mode & 0o777, 0o700)
        self.assertEqual(metrics["discovered"], 2000)
        self.assertEqual(metrics["related"], 5)
        self.assertEqual(metrics["qualified"], 60)
        self.assertEqual(metrics["withoutWebsiteInSample"], 20)
        self.assertEqual(len(set(metrics["discoveryIds"])), 100)
        self.assertTrue(all(int(x) <= 2000 for x in metrics["discoveryIds"]))
        self.assertEqual(len(set(metrics["qualificationIds"])), 60)
        self.assertTrue(all(int(x) <= 60 for x in metrics["qualificationIds"]))
        self.assertEqual(set(metrics["topTenIds"]), {str(i) for i in range(1, 11)})
        self.assertEqual(metrics["topTenIds"], metrics["qualificationIds"][:10])
        self.assertEqual(json.loads((self.output / "metrics.json").read_text()), metrics)
        self.assertIn("Pending", metrics["review"])
        discovery = read_csv(self.output / "discovery.csv")
        self.assertEqual({r["trade_to_check"] for r in discovery}, {"plumbing", "HVAC"})
        self.assertTrue(any(int(r["company_id"]) > 62 for r in discovery))
        self.assertTrue(all(r["verdict"] == "" for r in discovery))
        fit = read_csv(self.output / "qualification.csv")
        self.assertEqual(fit[0]["company"], "'=Shop 1")
        self.assertIn("[2001] phone", fit[0]["possible_duplicates"])
        self.assertIn("1234567890", fit[0]["contact_and_source"])
        self.assertIn("https://shop1.example", fit[0]["first_signal"])
        self.assertIn("Signal 1", fit[0]["second_signal"])
        rows = (self.output / "citations.jsonl").read_text().splitlines()
        self.assertEqual(len(rows), len(set(metrics["discoveryIds"] + metrics["qualificationIds"]
                                            + metrics["confirmedIds"])))
        with self.assertRaises(FileExistsError):
            audit(self.snapshot, self.output)

    def test_small_snapshot_keeps_exact_number_available(self):
        prepare(self.snapshot, count=60)
        metrics = audit(self.snapshot, self.output)
        self.assertEqual(len(set(metrics["discoveryIds"])), 60)

    def test_multiple_runs_do_not_get_mixed(self):
        prepare(self.snapshot, count=60)
        db = sqlite3.connect(self.snapshot)
        db.execute("""INSERT INTO search_runs(id,brief_id,query,status,result_limit,started_at)
            VALUES('run2','brief','test','paused',10,'today')""")
        db.commit()
        db.close()
        with self.assertRaisesRegex(SystemExit, "one approved search"):
            audit(self.snapshot, self.output)
        self.assertFalse(self.output.exists())


    def edit(self, name, update):
        path = self.output / (name + ".csv")
        rows = read_csv(path)
        if rows:
            fields = list(rows[0])
            update(rows)
            with path.open("w", encoding="utf-8-sig", newline="") as file:
                writer = csv.DictWriter(file, fieldnames=fields)
                writer.writeheader()
                writer.writerows(rows)

    def complete(self):
        def answers(rows):
            for r in rows:
                r.update(independent_source="https://example.com", review_date=NOW.date().isoformat(),
                         reviewer="R", disputed="no", verdict="unresolved", reason="blocked")
                for k in script["ROUTE"] + script["REVIEW"]:
                    if k in r and k not in ("second_reviewer", "true_operator") and not r[k]:
                        r[k] = "unknown"
                if "published_routes" in r:
                    r["published_routes"] = "blocked"
        for name in ("discovery", "confirmed", "qualification", "routes", "recovery", "collisions"):
            self.edit(name, answers)

    def test_second_blind_draw_unique_operators_locked_order(self):
        prepare(self.snapshot, 200)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            db.execute("""INSERT INTO operator_decisions(search_run_id,account_id,operator_id,
                        group_key,state,reason,usable_json,updated_at)
                        SELECT 'run',id,'operator'||id,'key'||id,'confirmed','test','{}','today'
                        FROM accounts WHERE cast(id AS INT) BETWEEN 63 AND 200""")
            db.execute("UPDATE operator_decisions SET operator_id='operator1' WHERE account_id='2'")
        result = audit(self.snapshot, self.output)
        self.assertEqual(result["confirmedSeed"], 56824)
        self.assertEqual(len(set(result["confirmedIds"])), 100)
        self.assertNotEqual(result["confirmedIds"], result["discoveryIds"])
        self.assertFalse({"1", "2"} <= set(result["confirmedIds"]))
        self.assertEqual(result, audit(self.snapshot, self.root / "repeat"))
        self.complete()
        self.assertFalse(validate(self.snapshot, self.output)["gates"]["confirmedAccuracy"])
        self.edit("confirmed", lambda rows: rows.reverse())
        with self.assertRaisesRegex(ValueError, "reordered"):
            validate(self.snapshot, self.output)

    def test_recovery_not_credited_to_another_office_or_purpose(self):
        phone = "+1 (303) 555-0110 x2"
        self.assertNotEqual(route_key(phone), route_key("3035550110 ext 02"))
        with self.assertRaises(ValueError):
            route_key("30355501102")
        item = dict(value=phone, location="Denver", purpose="company_main",
                    source="https://shop.example")
        row = dict(company_id="a", website="yes", true_operator="shop", verdict="supported",
                   published_routes=json.dumps([item]))
        record = dict(identity={"location": "Denver", "company_id": "a"},
                      contacts=[], observations=[], routes=[dict(item, citations=["a"],
                      kind="company_main", company_id="a", route_id="1", location="Boulder")])
        def score():
            return recovery([row], {"a": record}, {("a", "1")})["site.phone"]["confirmed"]
        self.assertEqual(score(), 0)
        record["routes"][0].update(location="Denver", purpose="support", kind="support")
        self.assertEqual(score(), 0)
        record["routes"][0].update(purpose="company_main", kind="company_main", company_id="b")
        self.assertEqual(score(), 0)
        record["routes"][0].update(company_id="a", operator="other")
        self.assertEqual(score(), 0)
        record["routes"][0].update(operator="shop")
        self.assertEqual(score(), 1)
        row["published_routes"] = json.dumps([dict(item, value="3035550110", extension="2")])
        self.assertEqual(score(), 1)
        row["published_routes"] = json.dumps([dict(item, value="3035550110", extension="02")])
        self.assertEqual(score(), 0)

    def test_zero_market_recovery_cannot_pass(self):
        common = dict(market="control", inputSha256="d"*64)
        answers = {"A": dict(common, expected=True, operator="entity", routes=[])}
        observed = {"A": dict(common, found=False, excluded=False, group="", extracted=[], usable=[])}
        self.assertFalse(compare(answers, observed, observed)["control"]["coveragePassed"])

    def test_reconciliation_cannot_erase_a_source_or_an_unread_page(self):
        from audit_protocol import reconcile
        row = dict(provider="public", edition="2026-09", record="1", page="3",
                   inputSha256="1"*64, read=True)
        result = dict(row, outcome="pending", account="a", reason="Under review")
        self.assertTrue(reconcile([row], [result]))
        self.assertFalse(reconcile([row], []))
        self.assertFalse(reconcile([row], [dict(result, read=False)]))
        self.assertFalse(reconcile([row], [dict(result, outcome="excluded")]))
        self.assertFalse(reconcile([row], [dict(result, edition="2026-10")]))
        self.assertFalse(reconcile([row], [dict(result, outcome="merged")]))

    def test_reconciliation_cannot_trim_both_sides_of_the_denominator(self):
        from audit_protocol import all_inputs
        from audit_snapshot import digest
        prepare(self.snapshot, 60)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            db.execute("""INSERT INTO business_observations
                        SELECT id,id,'registry','key-'||id,'today','{}' FROM accounts""")
        expected = [dict(provider="registry", record="key-"+str(k), account=str(k))
                    for k in range(1, 66)]
        self.assertTrue(all_inputs(self.snapshot, digest(self.snapshot), expected))
        self.assertFalse(all_inputs(self.snapshot, digest(self.snapshot), expected[:-1]))
        self.assertFalse(all_inputs(self.snapshot, "0"*64, expected))

    def test_release_requires_explicit_order_and_both_milestones(self):
        from audit_protocol import milestones
        record = dict(run="run", sameOrder=True, sameTotals=True, status="running",
                      counts=dict(candidates=2000, confirmed=2000, qualified=60))
        self.assertTrue(milestones(record, record))
        for key in ("sameOrder", "sameTotals"):
            altered = {k: v for k, v in record.items() if k != key}
            self.assertFalse(milestones(altered, record))
            self.assertFalse(milestones(record, altered))
        self.assertFalse(milestones(record, dict(record, run="another")))
        self.assertFalse(milestones(record, dict(record, counts=dict(record["counts"], qualified=59))))
        self.assertTrue(milestones(record, dict(record, status="complete",
                                                counts=dict(record["counts"], qualified=59))))

    def test_restore_requires_a_real_separate_copy_with_sidecars(self):
        from audit_protocol import restored
        import shutil
        first, second = self.root / "archive", self.root / "copy"
        first.mkdir()
        prepare(first / "project.sqlite3", 100)
        (first / "history").write_text("history")
        self.assertFalse(restored(first, first))
        shutil.copytree(first, second)
        self.assertTrue(restored(first, second))
        (second / "history").write_text("changed")
        self.assertFalse(restored(first, second))

    def test_independent_release_needs_every_market_and_correct_geography(self):
        from audit_holdout import complete_panel
        self.assertFalse(complete_panel({}, {}))
        row = dict(region="Northeast", kind="small", market="town", expected=True,
                   operator="x", site=False, registry=False)
        self.assertFalse(complete_panel({"a": row}, {"town": dict(coveragePassed=True, contactPassed=True)}))

    def test_full_panel_rejects_changed_negative_wrong_scope_and_merge_across_markets(self):
        from copy import deepcopy
        from audit_holdout import score_panel
        controls, truth, before, after = {}, {}, {}, {}
        strata = [(region, kind) for region in ("Northeast", "Midwest", "South", "West")
                  for kind in ("urban", "small")] + [("sealed", "offer")]
        for index, (region, kind) in enumerate(strata):
            for num in range(11):
                key = f"{index}.{num}"
                market = str(index)
                valid = num < 10
                controls[key] = dict(region=region, market=market, kind=kind,
                                     recordSha256="d"*64, expected=valid)
                channels = [dict(operator=key, location=market, purpose="main", value="3035550131 x3",
                                 source="https://public.example")] if valid else []
                truth[key] = dict(controls[key], inputSha256="e"*64, site=num != 0, registry=False,
                                  routes=channels, source="https://public.example", reviewer="R",
                                  operator=key, disputed=False)
                before[key] = dict(binarySha256="a"*64, inputSha256="e"*64, market=market,
                                   found=valid, group=key, excluded=False, extracted=[], usable=[], blocked=False)
                after[key] = dict(before[key], binarySha256="b"*64, extracted=channels, usable=channels)
        def score():
            return score_panel(controls, deepcopy(truth), deepcopy(before), deepcopy(after), "b"*64)[1]
        self.assertTrue(score())
        after["0.0"]["group"] = "8.0"
        self.assertFalse(score())
        after["0.0"]["group"] = "0.0"
        wrong = [dict(after["0.0"]["usable"][0], purpose="job applications")]
        after["0.0"].update(extracted=wrong, usable=wrong)
        self.assertFalse(score())
        truth["2.10"]["expected"] = True
        with self.assertRaisesRegex(ValueError, "Substituted"):
            score()

    def test_cross_market_rejects_unauthorized_invitation_or_omitted_match(self):
        from audit_protocol import cross_checks
        rows = [dict(cohort=cohort, binarySha256="a"*64, snapshotSha256=str(i)*64,
                     reviewer="R", disputed=False, eligible=22, reviewed=22,
                     shortlist=2, supportedShortlist=2, missed=1, contacts=23, correctContacts=22,
                     unauthorized=0, knownEligibleFixture=True)
                for i, cohort in enumerate(("tv", "literary", "restaurant", "research",
                                            "trades", "scheduling", "unseen"), 1)]
        self.assertTrue(cross_checks(rows, "a"*64))
        self.assertFalse(cross_checks(rows[:-1], "a"*64))
        self.assertFalse(cross_checks(rows[:-1] + [dict(rows[-1], snapshotSha256="1"*64)], "a"*64))
        rows[0].update(unauthorized=1)
        self.assertFalse(cross_checks(rows, "a"*64))
        rows[0].update(unauthorized=0, reviewed=21)
        self.assertFalse(cross_checks(rows, "a"*64))
        rows[0].update(reviewed=22, knownEligibleFixture=False)
        self.assertFalse(cross_checks(rows, "a"*64))

    def test_unseen_control_matches_locked_offer_and_completed_snapshot(self):
        from audit_protocol import control_snapshot
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            path = root / "snapshot.sqlite3"
            prepare(path, 62)
            with closing(sqlite3.connect(path)) as db:
                db.execute("UPDATE search_runs SET status='complete'")
                db.execute("UPDATE search_briefs SET json=json_set(json,'$.geography','City')")
                db.commit()
            locked = dict(query="test", geography="City")
            manifest = dict(binarySha256="a"*64, phases=["snapshot"], settings=locked)
            (root / "manifest.json").write_text(json.dumps(manifest))
            row, meta = control_result(path, "unseen", manifest)
            self.assertTrue(control_snapshot(root, row, locked))
            self.assertFalse(control_snapshot(root, row, dict(locked, query="other")))
            self.assertFalse(control_snapshot(root, row, dict(locked, geography="another state")))
            self.assertFalse(control_snapshot(root, dict(row, eligible=1), locked))
            self.assertFalse(control_snapshot(root, dict(row, binarySha256="c"*64), locked))
            meta["ui"]["shortlistIds"].reverse()
            path.with_suffix(".json").write_text(json.dumps(meta))
            self.assertFalse(control_snapshot(root, row, locked))

    def test_default_trades_button_requires_the_actual_example(self):
        from audit_protocol import control_snapshot
        from audit_review import TRADES_QUERY
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            path = root / "snapshot.sqlite3"
            prepare(path, 62)
            manifest = dict(binarySha256="b"*64, phases=["snapshot"],
                            settings=dict(query="", geography="Durango, CO"))
            (root / "manifest.json").write_text(json.dumps(manifest))
            for query in ("other", TRADES_QUERY):
                with closing(sqlite3.connect(path)) as db:
                    db.execute("UPDATE search_runs SET status='complete',query=?", (query,))
                    db.execute("UPDATE search_briefs SET json=json_set(json,'$.geography','Durango, CO')")
                    db.commit()
                row, _ = control_result(path, "trades", manifest)
                self.assertEqual(control_snapshot(root, row, {}), query == TRADES_QUERY)

    def test_extension_and_contact_review_required_for_credit(self):
        item = dict(value="3035550110 ext. 21", location="Denver", purpose="company_main",
                    source="https://shop.example")
        row = dict(company_id="a", website="yes", true_operator="shop", verdict="supported",
                   published_routes=json.dumps([item]))
        route = dict(company_id="a", route_id="1", value="+1 303-555-0110 x21", kind="company_main",
                     location="Denver", citations=["citation"])
        record = dict(identity={"location": "Denver", "company_id": "a"},
                      contacts=[], observations=[], routes=[route])
        def score(reviewed):
            return recovery([row], {"a": record}, reviewed)["site.phone"]["confirmed"]
        self.assertEqual(score(set()), 0)
        self.assertEqual(score({("a", "1")}), 1)
        route.update(value="3035550110 ext. 22")
        self.assertEqual(score({("a", "1")}), 0)

    def test_restart_evidence_requires_two_specific_active_stops(self):
        from audit_protocol import restart_events
        def event(phase, name, **kwargs):
            return dict(phase=phase, event=name, run="trial", **kwargs)
        events = [
            event("import", "approve"), event("import", "opened"),
            event("import", "quit-import", result="restart", importing=True,
                  status="running", candidates=10),
            event("research", "opened", candidates=11, checked=1),
            event("research", "quit-research", result="restart",
                  status="running", candidates=15, checked=4),
            event("resume", "opened", candidates=15),
            event("resume", "early"), event("resume", "checkpoint"),
            event("resume", "saved-rank-11", id="11"),
            event("resume", "desktop-checkpoint", result="pass", diagnostic=False, id="11")]
        self.assertTrue(restart_events(events, "trial"))
        self.assertFalse(restart_events(events, "another"))
        for removed in range(len(events)):
            self.assertFalse(restart_events(events[:removed]+events[removed+1:], "trial"))
        events[2]["importing"] = False
        self.assertFalse(restart_events(events, "trial"))

    def test_blind_inventory_cannot_be_resealed_or_edited_after_reveal(self):
        prepare(self.snapshot, 100)
        audit(self.snapshot, self.output)
        with self.assertRaisesRegex(ValueError, "verdict"):
            validate(self.snapshot, self.output, lock=True)
        self.complete()
        self.assertTrue(validate(self.snapshot, self.output, lock=True)["inventoryLocked"])
        self.assertTrue(validate(self.snapshot, self.output)["gates"]["blindInventory"])
        with self.assertRaises(FileExistsError):
            validate(self.snapshot, self.output, lock=True)
        self.edit("confirmed", lambda rows: rows[4].update(reason="edited"))
        self.assertFalse(validate(self.snapshot, self.output)["gates"]["blindInventory"])

    def test_missing_release_evidence_fails_closed(self):
        prepare(self.snapshot, 100)
        audit(self.snapshot, self.output)
        self.complete()
        report = validate(self.snapshot, self.output)
        for gate in ("bothMilestones", "restarts", "restore", "holdouts", "reconciliation",
                     "humanReview", "recovery", "repeat", "confirmedAccuracy"):
            self.assertFalse(report["gates"][gate])
        self.edit("discovery", lambda rows: rows[0].update(disputed="yes", second_reviewer="S"))
        self.assertFalse(validate(self.snapshot, self.output)["gates"]["noDisputes"])

    def test_baseline_cannot_claim_new_metrics(self):
        prepare(self.snapshot, 100)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            db.execute("DROP TABLE operator_decisions")
        metrics = audit(self.snapshot, self.output)
        self.assertIsNone(metrics["confirmed"])
        self.assertEqual(metrics["milestone"], "early")
        self.assertEqual(len(metrics["qualificationIds"]), 50)
        self.assertFalse(read_csv(self.output / "routes.csv")[0]["route_id"])

    def test_partial_shortlist_and_early_boundary(self):
        prepare(self.snapshot, 100)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            db.execute("UPDATE search_run_accounts SET result_tier='near_match' WHERE CAST(account_id AS INT)>2")
            db.execute("UPDATE operator_decisions SET operator_id='operator2' WHERE account_id='4'")
        early = self.root / "early.sqlite3"
        early.write_bytes(self.snapshot.read_bytes())
        report = audit(self.snapshot, self.output)
        initial = audit(early, self.root / "early.audit")
        self.assertEqual(report["topTenIds"], ["1", "2"])
        self.assertEqual(report["qualificationIds"][:50], initial["qualificationIds"])
        self.assertEqual(len(report["qualificationIds"]), 59)
        self.assertNotIn("4", report["qualificationIds"])
        self.assertEqual(report["discoveryIds"], initial["discoveryIds"])
        self.assertEqual(report["confirmed"], 61)
        self.assertFalse({"operator_id", "primary_contact_id", "rank"} &
                         set(read_csv(self.output / "discovery.csv")[0]))

    def test_hash_and_complete_fixed_draw(self):
        prepare(self.snapshot, 100)
        audit(self.snapshot, self.output)
        with self.assertRaisesRegex(ValueError, "verdict"):
            validate(self.snapshot, self.output)
        self.complete()
        result = validate(self.snapshot, self.output)
        self.assertEqual(result["fit"], [0, 60])
        self.assertEqual(result["primary"], [0, 60])
        self.assertFalse(result["auditPassed"])
        self.edit("qualification", lambda rows: rows.__setitem__(51, rows[52]))
        with self.assertRaisesRegex(ValueError, "duplicated"):
            validate(self.snapshot, self.output)
        self.edit("qualification", lambda rows: rows.pop())
        with self.assertRaisesRegex(ValueError, "missing"):
            validate(self.snapshot, self.output)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            db.execute("UPDATE accounts SET name='Changed' WHERE id='1'")
        with self.assertRaisesRegex(ValueError, "hash"):
            validate(self.snapshot, self.output)

    def test_alternate_cannot_rescue_primary_and_stale_sources_fail(self):
        prepare(self.snapshot, 100)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            db.execute("""INSERT INTO contacts(id,account_id,kind,value,evidence_id,confidence)
                        VALUES('alt','1','role_email','sales@example.org','office','high')""")
            db.execute("UPDATE operator_decisions SET usable_json=? WHERE account_id='1'",
                       ('{"phone":["office"],"alt":["office"]}',))
        audit(self.snapshot, self.output)
        self.complete()

        def approve(r):
            for k in script["ROUTE"][:-7]:
                r[k] = "yes"
            r["verdict"] = "supported"

        def good(rows):
            r = rows[0]
            r.update(verified_identity="yes", verified_trade="yes", verified_us_location="yes",
                     active="yes", unique_operator="yes", true_operator="shop-1", verdict="supported",
                     fact_one="Signal 0", fact_two="Signal 1")

        self.edit("routes", lambda rows: approve(rows[1]))
        self.edit("qualification", good)
        with self.assertRaisesRegex(ValueError, "primary"):
            validate(self.snapshot, self.output)
        self.edit("routes", lambda rows: approve(rows[0]))
        result = validate(self.snapshot, self.output)
        self.assertEqual(result["primary"], [1, 60])
        self.assertEqual(result["allUsable"], [2, 2])
        self.edit("qualification", lambda rows: rows[0].update(fact_two="Signal 0"))
        with self.assertRaisesRegex(ValueError, "repeated"):
            validate(self.snapshot, self.output)
        self.edit("routes", lambda rows: rows[0].update(review_date="2001-01-01"))
        with self.assertRaisesRegex(ValueError, "Stale"):
            validate(self.snapshot, self.output)

    def test_fiftieth_supported_match_after_row_fifty_and_precision_cutoff(self):
        prepare(self.snapshot, 100)
        with closing(sqlite3.connect(self.snapshot)) as db, db:
            for i in range(2, 61):
                key = str(i)
                db.execute("UPDATE accounts SET website_url=? WHERE id=?", (f"https://shop{i}.example", key))
                db.execute("""INSERT INTO evidence(id,account_id,source_url,source_kind,title,excerpt,
                            retrieved_at,content_hash,confidence,freshness)
                            VALUES(?,?,?,'company','home','Dispatch and schedule',?,'hash','high','fresh')""",
                           (key, key, f"https://shop{i}.example", NOW.isoformat()))
                db.execute("""INSERT INTO contacts(id,account_id,kind,value,evidence_id,confidence)
                            VALUES(?,?,'company_main',?,?,'high')""", (key, key, f"555000{i:04}", key))
                db.execute("UPDATE operator_decisions SET primary_contact_id=?,usable_json=? WHERE account_id=?",
                           (key, json.dumps({key: [key]}), key))
                db.execute("""UPDATE search_run_accounts SET matched_features_json=replace(
                            (SELECT matched_features_json FROM search_run_accounts WHERE account_id='1'),
                            'office',?) WHERE account_id=?""", (key, key))
        audit(self.snapshot, self.output)
        self.complete()

        def approve(rows):
            for r in rows[:57]:
                for k in script["ROUTE"][:-7]:
                    r[k] = "yes"
                r["verdict"] = "supported"

        def qualify(rows):
            for r in rows[:49] + [rows[56]]:
                r.update(verified_identity="yes", verified_trade="yes", verified_us_location="yes",
                         active="yes", unique_operator="yes", true_operator=r["company_id"],
                         verdict="supported", fact_one="Signal 0", fact_two="Signal 1")
        self.edit("routes", approve)
        self.edit("qualification", qualify)
        result = validate(self.snapshot, self.output)
        self.assertEqual(result["fit"], [50, 60])
        self.assertEqual(result["first50"], [49, 50])
        self.assertEqual(result["primary"], [57, 60])
        self.assertTrue(result["gates"]["primary"])
        self.assertTrue(result["gates"]["fit"])
        self.edit("routes", lambda rows: rows[55].update(verdict="fail"))
        self.assertFalse(validate(self.snapshot, self.output)["gates"]["primary"])

    def test_two_distinct_current_origins_owned_by_same_office(self):
        def evidence(origin):
            return {"source_kind": "verified_phone_record", "freshness": "fresh", "retired_at": None,
                    "retrieved_at": NOW.isoformat(), "excerpt": "Published office line",
                    "source_url": f"https://{origin}.example", "quality_flags": json.dumps([
                        "origin=" + origin, "operator=shop", "location=office", "phone=8005550123"])}
        row = {k: "yes" for k in script["ROUTE"]}
        row.update(company_id="shop", route_id="number", value="8005550123", evidence_ids='["a","b"]',
                   verdict="supported", review_date=NOW.date().isoformat(), reviewer="R", disputed="no",
                   reason="Independent current publications", independent_source="https://chamber.example")
        record = {"identity": {"website": None},
                  "evidence": {"a": evidence("chamber"), "b": evidence("agency")}}
        self.assertTrue(route_result(row, record, NOW, NOW))
        for item in record["evidence"].values():
            item["quality_flags"] = json.dumps(json.loads(item["quality_flags"]) + ["upstream=official"])
        with self.assertRaisesRegex(ValueError, "independent phone sources"):
            route_result(row, record, NOW, NOW)
        record["evidence"]["a"] = evidence("chamber")
        record["evidence"]["b"] = evidence("chamber")
        with self.assertRaisesRegex(ValueError, "independent phone sources"):
            route_result(row, record, NOW, NOW)
        record["evidence"]["b"] = evidence("agency")
        record["evidence"]["b"]["retrieved_at"] = "2020-01-01T00:00:00Z"
        with self.assertRaisesRegex(ValueError, "Stale"):
            route_result(row, record, NOW, NOW)

    def test_same_holdout_only_recovers_missing_contacts(self):
        common = {"market": "withheld", "inputSha256": "a"*64}
        truth = {"a": dict(common, operator="op1", expected=True, routes=["office"]),
                 "b": dict(common, operator="op2", expected=False, routes=[])}
        baseline = {"a": dict(common, found=True, excluded=False, group="g1", extracted=[], usable=[]),
                    "b": dict(common, found=False, excluded=False, group=None, extracted=[], usable=[])}
        after = {"a": dict(baseline["a"], extracted=["office"], usable=["office"]),
                 "b": dict(baseline["b"])}
        result = compare(truth, baseline, after)["withheld"]
        self.assertTrue(result["coveragePassed"])
        self.assertTrue(result["contactPassed"])
        after["b"]["found"] = True
        self.assertFalse(compare(truth, baseline, after)["withheld"]["coveragePassed"])
        after["b"]["inputSha256"] = "b"*64
        with self.assertRaisesRegex(ValueError, "input changed"):
            compare(truth, baseline, after)

    def test_pinned_revision_ignores_competing_commit(self):
        prepare(self.snapshot, 100)
        other = self.root / "revision.sqlite3"
        source = sqlite3.connect(self.snapshot)
        source.execute("PRAGMA journal_mode=WAL")
        def update():
            with closing(sqlite3.connect(self.snapshot)) as writer, writer:
                writer.execute("UPDATE search_run_accounts SET state='failed' WHERE account_id='1'")
        at = freeze(source, other, update)
        source.close()
        event = {"confirmed": 62, "qualified": 60, "candidates": 100, "shortlist": 10, "checked": 62}
        self.assertTrue(describe(other, event, at)[0]["sameTotals"])
        event["qualified"] = 59
        self.assertFalse(describe(other, event, at)[0]["sameTotals"])


if __name__ == "__main__":
    unittest.main()
