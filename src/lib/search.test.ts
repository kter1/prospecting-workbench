import { describe, expect, it } from "vitest";
import {
  blankRule,
  buildBrowserPreviewBrief,
  canRunAutomatically,
  coverageLabel,
  guidedSearchQueries,
  mergeSuggestedRules,
  parseKeywords,
  queryKeywords,
  safePublicWebsite,
  searchProgress,
  shortfallExplanation
} from "./search";

describe("prompt-first search helpers", () => {
  it("does not claim automatic coverage for guided-only briefs", () => {
    const brief = {
      discoveryLanes: [
        {
          id: "g",
          label: "Guided",
          mode: "guided" as const,
          source: "browser",
          reason: "",
          limitation: ""
        }
      ]
    };
    expect(canRunAutomatically(brief)).toBe(false);
    expect(coverageLabel(brief)).toBe("1 guided only");
  });

  it("clamps streamed progress", () => {
    expect(searchProgress({ status: "running", progressPercent: 37 })).toBe(37);
    expect(searchProgress({ status: "running", progressPercent: 109 })).toBe(100);
    expect(searchProgress({ status: "complete", progressPercent: 40 })).toBe(100);
    expect(searchProgress()).toBe(0);
  });

  it("never claims automatic coverage from the browser preview", () => {
    // The preview must not duplicate the Rust targeting compiler. It used to,
    // and the copies drifted; the desktop app owns category matching now.
    const brief = buildBrowserPreviewBrief(
      "voice intake for plumbing companies",
      "United States",
      25
    );
    expect(canRunAutomatically(brief)).toBe(false);
    expect(brief.segments).toEqual([]);
    expect(brief.positiveSignals).toEqual([]);
    expect(brief.interpreter).toBe("browser_preview");
    expect(brief.discoveryLanes.every((item) => item.source === "browser")).toBe(true);
    expect(brief.assumptions.join(" ")).toContain("browser preview");
    expect(brief.resultLimit).toBe(25);
    expect(brief.geography).toBe("United States");
  });

  it("does not blame the score band for candidates it never researched", () => {
    const truncated = shortfallExplanation({
      candidateCount: 40,
      researchedCount: 12,
      strongCount: 3
    });
    expect(truncated).toContain("28 of 40");
    expect(truncated).toContain("time budget");
    expect(truncated).toContain("never checked");
    expect(truncated).not.toContain("evidence band");

    const complete = shortfallExplanation({
      candidateCount: 40,
      researchedCount: 40,
      strongCount: 3
    });
    expect(complete).toContain("evidence band");
    expect(complete).not.toContain("time budget");

    expect(
      shortfallExplanation({ candidateCount: 0, researchedCount: 0, strongCount: 0 })
    ).toContain("No candidates were discovered");
  });

  it("builds usable guided queries when no curated segment matched", () => {
    // Reported failure: "Have a script for a pilot. Looking to get
    // representation and management" matches no category, and the old fallback
    // quoted the whole sentence and emitted the internal customerOutcome
    // placeholder as a search string, so all three links returned nothing.
    const brief = {
      query: "Have a script for a pilot. Looking to get representation and management",
      segments: [],
      positiveSignals: [],
      geography: "United States"
    };
    const queries = guidedSearchQueries(brief);
    expect(queries).toHaveLength(3);
    for (const query of queries) {
      expect(query).not.toContain("Address the business outcome");
      expect(query).not.toContain("Have a script for a pilot");
      expect(query).toContain("United States");
      expect(query.length).toBeLessThan(120);
    }
    expect(queries[0]).toContain("script");
    expect(queries[0]).toContain("representation");
    expect(queries[0]).not.toContain("looking");
    expect(queries[1]).toContain("directory");
  });

  it("uses only public policy terms and geography for TV producer searches", () => {
    const pitch = "Private working title and unpublished logline";
    const brief = buildBrowserPreviewBrief(pitch, "  Los Angeles, CA  ", 10);
    const lane = brief.discoveryLanes[0];
    const expected = [
      '"production company" television "accepting queries" Los Angeles, CA',
      '"TV series" producer "submission guidelines" Los Angeles, CA',
      '"production company" television "query form" Los Angeles, CA'
    ];
    for (const identifier of [
      { segments: [{ id: "tv_production", label: pitch }] },
      {
        positiveSignals: [{ ...blankRule([]), id: "tv_queries", label: pitch, keywords: [pitch] }]
      },
      { discoveryLanes: [{ ...lane, id: "tv-production" }] },
      { discoveryLanes: [{ ...lane, id: "producer-policies" }] },
      { discoveryLanes: [{ ...lane, source: "tv_policy_sites" }] }
    ]) {
      expect(guidedSearchQueries({ ...brief, ...identifier })).toEqual(expected);
    }
  });

  it("keeps ordinary business discovery for unrelated TV services", () => {
    const brief = buildBrowserPreviewBrief("TV repair shops", "Ohio", 10);
    brief.segments = [{ id: "repair", label: "TV repairs" }];
    expect(guidedSearchQueries(brief)[0]).toBe('"TV repairs" "about us" Ohio');
  });

  it("keeps segment labels when the brief did match a category", () => {
    const queries = guidedSearchQueries({
      query: "voice intake for plumbers",
      segments: [{ id: "plumber", label: "Plumbing services", discoveryCategory: "plumber" }],
      positiveSignals: [
        {
          id: "after_hours",
          label: "After-hours service",
          component: "signal",
          keywords: [],
          points: 55,
          hardGate: false
        }
      ],
      geography: "Ohio"
    });
    expect(queries[0]).toBe('"Plumbing services" "about us" Ohio');
    expect(queries[2]).toContain("After-hours service");
  });

  it("extracts salient keywords and drops filler", () => {
    expect(queryKeywords("Looking to get representation and management for my script")).toEqual([
      "representation",
      "management",
      "script"
    ]);
    expect(queryKeywords("")).toEqual([]);
    expect(queryKeywords("the and of to")).toEqual([]);
  });

  it("only allows explicit public web links", () => {
    expect(safePublicWebsite("https://example.com/about")).toBe("https://example.com/about");
    expect(safePublicWebsite("http://example.com")).toBe("http://example.com/");
    expect(safePublicWebsite("file:///tmp/prospect")).toBeUndefined();
    expect(safePublicWebsite("javascript:alert(1)")).toBeUndefined();
    expect(safePublicWebsite("not a url")).toBeUndefined();
  });
});

describe("signal editing helpers", () => {
  const rule = (id: string, label: string) => ({
    id,
    label,
    component: "signal" as const,
    keywords: ["a phrase"],
    points: 45,
    hardGate: false,
    origin: "pack" as const
  });

  it("parses comma-separated keywords and keeps quoted phrases whole", () => {
    expect(
      parseKeywords(' now hiring servers, weekly pay ,, "locations", "one, two", Weekly Pay')
    ).toEqual(["now hiring servers", "weekly pay", '"locations"', '"one, two"']);
    expect(parseKeywords('""')).toEqual([]);
  });

  it("merges suggestions without duplicating or replacing existing rules", () => {
    const edited = {
      ...rule("hourly_hiring", "Hiring hourly staff"),
      keywords: ["edited by the user"]
    };
    const merged = mergeSuggestedRules(
      [edited],
      [
        rule("hourly_hiring", "Anything"),
        rule("model_x", "hiring HOURLY staff "),
        rule("model_tips", "Tipped staff")
      ]
    );
    expect(merged.map((item) => item.id)).toEqual(["hourly_hiring", "model_tips"]);
    expect(merged[0].keywords).toEqual(["edited by the user"]);
    expect(
      mergeSuggestedRules([rule("a", "A")], [rule("b", "B"), rule("c", "C")], 2).map(
        (item) => item.id
      )
    ).toEqual(["a", "b"]);
  });

  it("creates blank rules with unique ids", () => {
    const first = blankRule([]);
    expect(first.origin).toBe("user");
    expect(blankRule([first, { ...first, id: "user_2" }]).id).toBe("user_3");
  });
});
