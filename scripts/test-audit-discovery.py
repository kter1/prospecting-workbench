"""Offline audit checks against the application migrations and generated rows."""
import csv
import json
from pathlib import Path
import runpy
import sqlite3
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
audit = runpy.run_path(str(HERE / "audit-discovery.py"))["audit"]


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
    db.commit()
    db.close()


def read_csv(path):
    with path.open(encoding="utf-8-sig", newline="") as file:
        return list(csv.DictReader(file))


class AuditTests(unittest.TestCase):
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
        self.assertEqual(len(set(metrics["qualificationIds"])), 50)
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
        self.assertEqual(len(rows), len(set(metrics["discoveryIds"] + metrics["qualificationIds"])))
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


if __name__ == "__main__":
    unittest.main()
