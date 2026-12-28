import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../api";
import { buildBrowserPreviewBrief } from "../lib/search";
import type { ProspectPackage, SearchRun, SearchRunAccount } from "../types";
import { DiscoverView } from "./DiscoverView";

const QUERY = "I sell payroll and shift scheduling software to restaurants with hourly staff";

function candidate(
  name: string,
  resultTier: SearchRunAccount["resultTier"],
  score: number
): SearchRunAccount {
  return {
    account: { id: name, name, status: "researched", createdAt: "2026-01-01T00:00:00Z" },
    state:
      resultTier === "strong"
        ? "qualified"
        : resultTier === "excluded"
          ? "rejected"
          : "needs_review",
    discoverySource: "OpenStreetMap",
    discoveryReason: `${name} is a mapped restaurant.`,
    score,
    evidenceConfidence: "high",
    rejectionReasons: [],
    matchedFeatures: [],
    resultTier
  } as SearchRunAccount;
}

function run(overrides: Partial<SearchRun>): SearchRun {
  return {
    id: "run-1",
    query: QUERY,
    briefId: "brief-1",
    status: "complete",
    progressCompleted: 3,
    progressTotal: 3,
    progressPercent: 100,
    progressStage: "Complete",
    resultLimit: 10,
    candidateCount: 3,
    researchedCount: 3,
    strongCount: 1,
    nearMatchCount: 1,
    warnings: [],
    startedAt: "2026-01-01T00:00:00Z",
    completedAt: "2026-01-01T00:01:05Z",
    accounts: [],
    ...overrides
  } as SearchRun;
}

function setup(props: Partial<ComponentProps<typeof DiscoverView>> = {}) {
  const handlers = {
    onInterpret: vi.fn(async (query: string, geography: string, limit: number) =>
      buildBrowserPreviewBrief(query, geography, limit)
    ),
    onStart: vi.fn(async () => undefined),
    onOpenAccount: vi.fn()
  };
  const view = (changes: Partial<ComponentProps<typeof DiscoverView>> = {}) => (
    <DiscoverView
      capabilities={[]}
      recentRuns={[]}
      requestConfirm={vi.fn()}
      onCancel={vi.fn()}
      onClearRun={vi.fn()}
      onClearHistory={vi.fn()}
      onOpenRun={vi.fn(async () => undefined)}
      onLibraryAction={vi.fn()}
      onImport={vi.fn()}
      onDiscover={vi.fn(async () => [])}
      onAddResults={vi.fn()}
      {...handlers}
      {...props}
      {...changes}
    />
  );
  const { rerender } = render(view());
  return {
    ...handlers,
    user: userEvent.setup(),
    update: (changes: Partial<ComponentProps<typeof DiscoverView>>) => rerender(view(changes))
  };
}

const description = () => screen.getByRole("textbox", { name: "What you sell and who buys it" });

function pkg(id: string): ProspectPackage {
  return {
    account: candidate(id, "strong", 81).account,
    people: [],
    contacts: [],
    signals: [],
    suppressed: false,
    evidence: ["other", "cited"].map((key) => ({
      id: key,
      accountId: id,
      title: key,
      sourceKind: "rule_excerpt",
      sourceUrl: `https://example.com/${key}`,
      excerpt: `${key} line for ${id}`,
      retrievedAt: "2026-01-01T00:00:00Z",
      contentHash: "test",
      confidence: "high",
      freshness: "fresh",
      qualityFlags: []
    }))
  };
}
function withClaim(name: string) {
  const row = candidate(name, "strong", 81);
  row.matchedFeatures.push({
    ruleId: "hours",
    label: "Weekend hours",
    component: "signal",
    value: "present",
    pointsAwarded: 45,
    evidenceIds: ["cited"],
    confidence: "high"
  });
  return row;
}
describe("DiscoverView", () => {
  beforeEach(() => {
    vi.spyOn(api, "getProspectPackage").mockImplementation(async (id) => pkg(id));
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });
  it("shows a plan for review and runs nothing until the user starts it", async () => {
    const { onInterpret, onStart, user } = setup();
    fireEvent.change(description(), { target: { value: QUERY } });
    await user.click(screen.getByRole("button", { name: "Build search plan" }));

    expect(onInterpret).toHaveBeenCalledWith(QUERY, "United States", 10, undefined);
    const plan = await screen.findByRole("region", { name: "Search plan" });
    expect(within(plan).getByText("Nothing has run yet")).toBeInTheDocument();
    expect(onStart).not.toHaveBeenCalled();
  });

  it("refuses to plan a second search while one is running", async () => {
    const { onInterpret, user } = setup({
      activeRun: run({ status: "running", completedAt: undefined })
    });
    fireEvent.change(description(), { target: { value: QUERY } });
    await user.click(screen.getByRole("button", { name: "Build search plan" }));

    expect(onInterpret).not.toHaveBeenCalled();
    expect(screen.getByText(/Another automatic search is still running/)).toBeInTheDocument();
  });

  it("separates strong matches, near matches and exclusions and shows the reason", async () => {
    const { user } = setup({
      activeRun: run({
        accounts: [
          candidate("Lone Star Grill", "strong", 82),
          candidate("Bluebonnet Diner", "near_match", 61),
          { ...candidate("Closed Cafe", "excluded", 10), rejectionReasons: ["Outside geography"] }
        ]
      })
    });

    const strong = screen.getByRole("region", { name: "Shortlist" });
    expect(within(strong).getByText("Lone Star Grill")).toBeInTheDocument();
    expect(screen.queryByText("Bluebonnet Diner")).toBeNull();
    expect(screen.queryByText("Closed Cafe")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Watchlist 1" }));
    expect(screen.getByRole("article", { name: "Bluebonnet Diner" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Excluded 1" }));
    expect(
      within(screen.getByRole("article", { name: "Closed Cafe" })).getByText("Outside geography")
    ).toBeInTheDocument();
    expect(screen.getByText("Finished in 1m 5s")).toBeInTheDocument();
  });

  it("opens a candidate in the context of the run that found it", async () => {
    const { onOpenAccount, user } = setup({
      activeRun: run({ accounts: [candidate("Lone Star Grill", "strong", 82)] })
    });
    await user.click(
      within(screen.getByRole("heading", { name: "Lone Star Grill" })).getByRole("button")
    );
    expect(onOpenAccount).toHaveBeenCalledWith("Lone Star Grill", "run-1");
  });

  it("says plainly when a finished run found nothing", () => {
    setup({ activeRun: run({ candidateCount: 0, strongCount: 0, nearMatchCount: 0 }) });
    expect(screen.getByText(/No automatic candidates were returned/)).toBeInTheDocument();
  });
  it("keeps a filtered selection through ranking changes and shows only its cited excerpts", async () => {
    const pending: SearchRunAccount = {
      ...candidate("North Cafe", "excluded", 0),
      state: "researching"
    };
    const { user, update } = setup({
      activeRun: run({ status: "running", accounts: [pending, withClaim("North Grill")] })
    });
    await user.click(screen.getByRole("button", { name: "Checking 1" }));
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "north" } });
    update({
      activeRun: run({
        accounts: [withClaim("North Grill"), withClaim("South Grill"), withClaim("North Cafe")]
      })
    });
    expect(screen.getByRole("button", { name: "Shortlist 2" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(await screen.findByText("cited line for North Cafe")).toBeVisible();
    expect(screen.queryByText("other line for North Cafe")).toBeNull();
    expect(screen.getByRole("searchbox")).toHaveValue("north");
    expect(api.getProspectPackage).toHaveBeenCalledWith("North Cafe", "run-1");
  });

  it("discards a late evidence response when the user switches companies", async () => {
    let finish!: (value: ProspectPackage) => void;
    vi.mocked(api.getProspectPackage).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        })
    );
    const { user } = setup({ activeRun: run({ accounts: [withClaim("Oak"), withClaim("Pine")] }) });
    await user.click(screen.getByRole("button", { name: /^Pine / }));
    await screen.findByText("cited line for Pine");
    await act(async () => finish(pkg("Oak")));
    expect(screen.queryByText("cited line for Oak")).toBeNull();
    expect(screen.getByText("cited line for Pine")).toBeVisible();
  });

  it("compares two selected companies across lists, with their own evidence and missing facts", async () => {
    const near = {
      ...withClaim("Pine"),
      resultTier: "near_match" as const,
      rejectionReasons: ["No current phone"]
    };
    const { user } = setup({ activeRun: run({ accounts: [withClaim("Oak"), near] }) });
    await user.click(screen.getByRole("checkbox", { name: "Select Oak" }));
    await user.click(screen.getByRole("button", { name: "Watchlist 1" }));
    await user.click(screen.getByRole("checkbox", { name: "Select Pine" }));
    await user.click(screen.getByRole("button", { name: "Compare two" }));
    const columns = within(screen.getByRole("region", { name: "Compare companies" }));
    expect(columns.getAllByText("Why this one")).toHaveLength(2);
    expect(columns.getAllByText("What's missing")).toHaveLength(2);
    expect(
      await within(columns.getByRole("article", { name: "Oak" })).findByText("cited line for Oak")
    ).toBeVisible();
    expect(
      await within(columns.getByRole("article", { name: "Pine" })).findByText("cited line for Pine")
    ).toBeVisible();
    expect(columns.getByText("No current phone")).toBeVisible();
  });

  it("offers resume only for unfinished checks and never schedules without an explicit action", async () => {
    const onSchedule = vi.fn(async () => {});
    const onResume = vi.fn(async () => {});
    const { user, update } = setup({
      onSchedule,
      onResume,
      activeRun: run({
        status: "cancelled",
        accounts: [{ ...candidate("Oak", "excluded", 0), state: "screening" }]
      })
    });
    expect(onSchedule).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Resume checks" }));
    expect(onResume).toHaveBeenCalledTimes(1);
    update({ activeRun: run({ accounts: [withClaim("Oak")] }) });
    expect(screen.queryByRole("button", { name: "Resume checks" })).toBeNull();
    await user.click(screen.getByText(/Continuous discovery/));
    await user.click(screen.getByRole("checkbox", { name: "Recheck watchlist" }));
    expect(onSchedule).toHaveBeenLastCalledWith(0, true);
    update({ schedule: { intervalHours: 0, watchEnabled: true } });
    await user.selectOptions(screen.getByRole("combobox", { name: "Repeat search" }), "168");
    expect(onSchedule).toHaveBeenLastCalledWith(168, true);
  });

  it.each(["complete", "failed"] as const)(
    "resumes a waiting source with no unfinished companies after a %s run",
    async (status) => {
      const onResume = vi.fn(async () => {});
      const source = {
        source: "OpenStreetMap",
        area: "Denver",
        status: "waiting",
        records: 0,
        detail: "Timed out",
        bytes: 0
      };
      const { user, update } = setup({ onResume, activeRun: run({ status, coverage: [source] }) });
      expect(onResume).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: "Resume source checks" }));
      expect(onResume).toHaveBeenCalledOnce();
      update({ activeRun: run({ status, coverage: [{ ...source, source: "US coverage" }] }) });
      expect(screen.queryByRole("button", { name: "Resume source checks" })).toBeNull();
    }
  );

  it("submits seeds only with the reviewed size range and the approved plan", async () => {
    const onImportForSearch = vi.fn(async () => {});
    const { user, onInterpret } = setup({ onImportForSearch });
    await user.click(screen.getByRole("button", { name: "AI receptionist for trades" }));
    await user.click(screen.getByRole("button", { name: "Build search plan" }));
    expect(onInterpret).toHaveBeenCalledWith(
      "I sell an AI receptionist to small businesses like plumbing and HVAC companies",
      "United States",
      10,
      undefined
    );
    const size = screen.getByRole("textbox", { name: /Required employee count/ });
    const start = screen.getByRole("button", { name: "Approve plan and check websites" });
    fireEvent.change(screen.getByRole("textbox", { name: "Company websites for this plan" }), {
      target: { value: "example.com" }
    });
    fireEvent.change(size, { target: { value: "50-1" } });
    expect(start).toBeDisabled();
    fireEvent.change(size, { target: { value: "1-50, 75+" } });
    await user.click(start);
    expect(onImportForSearch).toHaveBeenCalledWith(
      "example.com",
      expect.objectContaining({ approved: true, companySizes: ["1-50", "75+"] })
    );
  });

  it("uses fixed TV eligibility checks and explains permission before search", async () => {
    const onInterpret = vi.fn(async (query: string) => ({
      ...buildBrowserPreviewBrief(query, "United States", 10),
      segments: [{ id: "tv_production", label: "TV production" }]
    }));
    const { user } = setup({ onInterpret });
    await user.click(screen.getByRole("button", { name: "Open TV queries" }));
    await user.click(screen.getByRole("button", { name: "Build search plan" }));
    expect(screen.getByText(/does not authorize sending scripts/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add a signal" })).toBeNull();
  });
  it("never substitutes another quote or shows a withdrawn TV query route", async () => {
    const row = withClaim("Producer");
    row.matchedFeatures[0] = {
      ...row.matchedFeatures[0],
      ruleId: "tv_route",
      label: "Obsolete query channel",
      evidenceIds: ["retired"]
    };
    setup({ activeRun: run({ accounts: [row] }) });
    expect(await screen.findByText(/Refresh before outreach/)).toBeVisible();
    expect(screen.queryByText(/Obsolete query channel/)).toBeNull();
    expect(screen.queryByText(/other line/)).toBeNull();
    expect(screen.queryByText(/cited line/)).toBeNull();
  });

  it("withholds a previously approved TV channel when its exact evidence has aged", async () => {
    const row = withClaim("Studio");
    row.matchedFeatures[0] = {
      ...row.matchedFeatures[0],
      ruleId: "tv_route",
      label: "Former TV query channel"
    };
    const result = pkg("Studio");
    result.evidence[1].freshness = "aging";
    vi.mocked(api.getProspectPackage).mockResolvedValue(result);
    setup({ activeRun: run({ accounts: [row] }) });
    expect(await screen.findByText(/Refresh before outreach/)).toBeVisible();
    expect(screen.queryByText(/Former TV query channel|No flagged gaps/)).toBeNull();
  });

  it("keeps pass reasons advisory and re-scores only the previous run after approval", async () => {
    const original = buildBrowserPreviewBrief(QUERY, "Texas", 10);
    vi.spyOn(api, "getSearchBrief").mockResolvedValue(original);
    const onClearRun = vi.fn();
    const { user, update, onStart } = setup({
      activeRun: run({ accounts: [withClaim("Oak"), candidate("Pine", "near_match", 65)] }),
      onClearRun,
      passes: [["Outside market", 3]]
    });
    await user.click(screen.getByRole("button", { name: "Edit signals and re-score" }));
    expect(onClearRun).toHaveBeenCalledOnce();
    update({ activeRun: undefined });
    expect(screen.getByText("Outside market · 3 passes")).toBeVisible();
    expect(screen.getByText(/1 of 2 companies reached/)).toBeVisible();
    await user.click(screen.getByText("Edit boundaries"));
    const threshold = screen.getByRole("spinbutton", { name: "Qualification threshold" });
    fireEvent.change(threshold, { target: { value: "60" } });
    expect(screen.getByText(/2 of 2 companies reached/)).toBeVisible();
    expect(onStart).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Re-score 2 candidates" }));
    expect(onStart).toHaveBeenCalledWith(
      expect.objectContaining({
        id: expect.not.stringMatching(original.id),
        exclusions: [],
        geography: "Texas",
        qualificationThreshold: 60,
        approved: true
      }),
      "run-1"
    );
  });

  it("reports per-source results and keeps failed source details visible", async () => {
    const row = withClaim("Oak");
    row.account.websiteUrl = "https://example.com/";
    row.assessment = {
      total: 81,
      icpFit: 90,
      signalRelevance: 90,
      personaFit: 0,
      evidenceContactability: 100,
      reasons: [],
      hardGates: [{ label: "Published business contact", status: "pass", reason: "Current route." }]
    };
    const { user } = setup({
      activeRun: run({
        accounts: [row, { ...candidate("Pine", "excluded", 0), state: "failed" }],
        warnings: [
          { source: "Wikidata", message: "Timed out", usedCachedResults: true, cacheAgeHours: 7 }
        ]
      })
    });
    expect(screen.getByText(/Timed out/)).toHaveTextContent(/cached results from 7h ago/);
    await user.click(screen.getByText(/Source coverage/));
    const group = within(screen.getByRole("row", { name: /OpenStreetMap/ }));
    expect(group.getAllByRole("cell").map((cell) => cell.textContent)).toEqual([
      "2",
      "1",
      "1",
      "1",
      "0",
      "0",
      "1",
      "0"
    ]);
  });
});

describe("Shortlist review", () => {
  beforeEach(() => {
    vi.spyOn(api, "getProspectPackage").mockImplementation(async (id) => pkg(id));
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });
  function scored(name: string, score: number) {
    const item = withClaim(name);
    item.score = score;
    item.resultTier = score >= 90 ? "strong" : "near_match";
    item.assessment = {
      total: score,
      icpFit: 90,
      signalRelevance: 90,
      personaFit: 0,
      evidenceContactability: 100,
      reasons: [{ text: "Weekend hours", evidenceIds: ["cited"] }],
      hardGates: [{ label: "Published business contact", status: "pass", reason: "Checked" }]
    };
    return item;
  }
  it("follows early results until a user picks a company, then preserves it when ranks change", async () => {
    const updating = { status: "running" as const, completedAt: undefined };
    const { user, update } = setup({
      activeRun: run({ ...updating, accounts: [{ ...withClaim("One"), state: "researching" }] })
    });
    expect(screen.getByRole("region", { name: "Shortlist" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Checking 1" })).toBeVisible();
    const one = scored("One", 76);
    const two = scored("Two", 94);
    update({ activeRun: run({ ...updating, accounts: [two, one] }) });
    expect(screen.getByRole("article", { name: "Two" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Watchlist 1" }));
    update({ activeRun: run({ accounts: [two, scored("One", 91)] }) });
    expect(screen.getByRole("article", { name: "One" })).toBeVisible();
  });

  it("distinguishes qualified leads from missing evidence and previews a wider range before re-scoring", async () => {
    const previous = buildBrowserPreviewBrief(QUERY, "Texas", 10);
    vi.spyOn(api, "getSearchBrief").mockResolvedValue(previous);
    const unknown = scored("Unconfirmed", 84);
    if (unknown.assessment) unknown.assessment.hardGates[0].status = "unknown";
    const held = scored("Held", 83);
    held.account.status = "suppressed";
    const { user, onStart, update } = setup({
      activeRun: run({
        accounts: [
          scored("Strong", 94),
          scored("Eligible", 79),
          unknown,
          held,
          { ...scored("Low", 84), evidenceConfidence: "low" },
          candidate("Ineligible", "near_match", 86)
        ]
      })
    });
    await user.click(screen.getByRole("button", { name: "See qualified" }));
    expect(screen.getByRole("article", { name: "Eligible" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Watchlist 1" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    await user.click(screen.getByRole("button", { name: "Review wider shortlist" }));
    update({ activeRun: undefined });
    expect(await screen.findByText("1 → 2 shortlisted")).toBeVisible();
    expect(onStart).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: /Tight/ }));
    expect(screen.getByText("1 → 1 shortlisted")).toBeVisible();
    await user.click(screen.getByRole("button", { name: /Wide/ }));
    await user.click(screen.getByRole("button", { name: "Re-score 6 candidates" }));
    expect(onStart).toHaveBeenCalledWith(
      expect.objectContaining({ qualityBand: 20, qualificationThreshold: 70, approved: true }),
      "run-1"
    );
  });
  it("surfaces cited TV policy leads separately from permission and generic directory hits", async () => {
    const producer = candidate("Film House", "near_match", 40);
    producer.matchedFeatures.push({
      ...withClaim("Example").matchedFeatures[0],
      ruleId: "tv_related_policy",
      component: "policy",
      label: "Check the pitch process."
    });
    const { user } = setup({
      activeRun: run({
        query: "TV producers accepting open queries",
        strongCount: 0,
        accounts: [candidate("Directory Studio", "near_match", 42), producer]
      })
    });
    expect(screen.getByRole("article", { name: "Film House" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Review policies" }));
    expect(screen.getByRole("button", { name: "Watchlist 1" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(screen.queryByText("Directory Studio")).toBeNull();
    expect(screen.queryByText("Ready to review")).toBeNull();
    expect(screen.getByRole("button", { name: "Shortlist 0" })).toBeVisible();
  });

  it("supports keyboard navigation, filtering across fields and saving the visible prospect", async () => {
    const north = withClaim("North");
    north.account.location = "Denver";
    const save = vi.fn();
    const { user } = setup({
      onLibraryAction: save,
      activeRun: run({ accounts: [north, withClaim("East")] })
    });
    const sort = screen.getByRole("combobox", { name: "Sort companies" });
    await user.selectOptions(sort, "name");
    const east = screen.getByRole("button", { name: /^East ·/ });
    fireEvent.keyDown(east, { key: "ArrowDown" });
    expect(screen.getByRole("article", { name: "North" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Previous company" }));
    expect(screen.getByRole("article", { name: "East" })).toBeVisible();
    await user.type(screen.getByRole("searchbox"), "denver weekend");
    await user.click(screen.getByRole("button", { name: "Save prospect" }));
    expect(save).toHaveBeenCalledWith(["North"], "save");
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(screen.getByRole("button", { name: "Shortlist 2" })).toBeVisible();
  });

  it("uses the original query for a fresh approved run without reusing candidates", async () => {
    const original = buildBrowserPreviewBrief(QUERY, "Texas", 10);
    original.discoveryLanes[0].mode = "automatic";
    original.interpreter = "manual_rules";
    const suggest = vi.spyOn(api, "suggestSignalRules");
    vi.spyOn(api, "getSearchBrief").mockResolvedValue(original);
    const { user, update, onStart } = setup({ activeRun: run({ accounts: [] }) });
    await user.click(screen.getByRole("button", { name: "Review & run again" }));
    update({ activeRun: undefined });
    expect(suggest).not.toHaveBeenCalled();
    expect(onStart).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: /Start search · 10 shortlist slots/ }));
    expect(onStart).toHaveBeenCalledWith(
      expect.objectContaining({ query: QUERY, approved: true, geography: "Texas" }),
      undefined
    );
  });
});

describe("Paged discovery", () => {
  const original = {
    discovered: 10000,
    checked: 720,
    qualified: 50,
    shortlist: 10,
    checking: 9280,
    watchlist: 650,
    excluded: 60,
    failed: 2
  };
  const related = {
    discovered: 260,
    checked: 22,
    qualified: 3,
    shortlist: 1,
    checking: 238,
    watchlist: 18,
    excluded: 3,
    failed: 0
  };
  const page = { total: 10, offset: 0, limit: 25, original, related };
  const activeRun = run({
    candidateCount: 10000,
    researchedCount: 720,
    strongCount: 10,
    page,
    coverage: [
      {
        source: "Public directory",
        area: "Denver",
        status: "waiting",
        records: 300,
        detail: "Retry soon",
        bytes: 1000
      },
      {
        source: "US coverage",
        area: "Colorado",
        status: "pending",
        records: 0,
        detail: "No coverage yet",
        bytes: 0
      }
    ]
  });
  beforeEach(() => {
    vi.spyOn(api, "getProspectPackage").mockImplementation(async (id) => pkg(id));
    vi.spyOn(api, "getSearchPage").mockImplementation(async (_, q) => {
      const counts = page[q.audience];
      const total = q.filter ? 1 : q.view === "all" ? counts.discovered : counts[q.view];
      return {
        ...activeRun,
        page: { ...page, total, offset: q.offset },
        accounts: Array.from(
          { length: Math.max(0, Math.min(q.limit, total - q.offset)) },
          (_, i) => {
            const rank = q.filter ? 9999 : q.offset + i + 1;
            const item = withClaim(`${q.audience === "related" ? "Electrician" : "Shop"} ${rank}`);
            item.rank = rank;
            if (rank > counts.shortlist) item.resultTier = "near_match";
            return item;
          }
        )
      };
    });
  });
  afterEach(() => vi.restoreAllMocks());

  it("opens the shortlist first and lets the seller review and save number 11", async () => {
    const save = vi.fn();
    const onRemember = vi.fn();
    const { user, onOpenAccount, update } = setup({ activeRun, onLibraryAction: save, onRemember });
    await screen.findByRole("article", { name: "Shop 1" });
    expect(screen.getByRole("button", { name: "Shortlist 10" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(screen.queryByRole("button", { name: /^Shop 11 ·/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Qualified 50" }));
    await user.click(await screen.findByRole("button", { name: /^Shop 11 ·/ }));
    expect(await screen.findByText("cited line for Shop 11")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Save prospect" }));
    expect(save).toHaveBeenCalledWith(["Shop 11"], "save");
    await user.click(screen.getByRole("button", { name: "Open prospect" }));
    expect(onOpenAccount).toHaveBeenCalledWith("Shop 11", "run-1");
    const position = onRemember.mock.calls[0][0];
    expect(position).toMatchObject({ view: "Qualified", runId: "run-1", audience: "original" });
    update({ activeRun: undefined });
    update({ activeRun, returnToId: "Shop 11", position });
    expect(await screen.findByText("11 of 50 · Qualified")).toBeVisible();
    expect(screen.getByRole("article", { name: "Shop 11" })).toBeVisible();
  });

  it("does not restart a slow page read on overview progress", async () => {
    let finish!: (value: SearchRun) => void;
    vi.mocked(api.getSearchPage).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        })
    );
    const running = { ...activeRun, status: "running" as const };
    const { update } = setup({ activeRun: running });
    update({ activeRun: { ...running, page: { ...page }, progressCompleted: 4 } });
    expect(api.getSearchPage).toHaveBeenCalledOnce();
    await act(async () => {
      finish({ ...running, accounts: [withClaim("Original request")] });
    });
    expect(screen.getByRole("article", { name: "Original request" })).toBeVisible();
  });

  it("discards an original-market response after the seller switches audiences", async () => {
    let finish!: (value: SearchRun) => void;
    vi.mocked(api.getSearchPage).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        })
    );
    const { user } = setup({ activeRun });
    await user.click(screen.getByRole("button", { name: "Related markets · 260" }));
    await screen.findByRole("article", { name: "Electrician 1" });
    await act(async () => {
      finish({ ...activeRun, accounts: [withClaim("Shop 1")] });
    });
    expect(screen.queryByRole("article", { name: "Shop 1" })).toBeNull();
    expect(screen.getByRole("article", { name: "Electrician 1" })).toBeVisible();
  });

  it("opens a zero-count Qualified view and displays the empty state", async () => {
    const { user } = setup({ activeRun });
    await screen.findByRole("article", { name: "Shop 1" });
    vi.mocked(api.getSearchPage).mockResolvedValueOnce({
      ...activeRun,
      page: { ...page, total: 0, original: { ...original, qualified: 0, shortlist: 0 } },
      accounts: []
    });
    await user.click(screen.getByRole("button", { name: "Qualified 50" }));
    expect(await screen.findByRole("button", { name: "Qualified 0" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(screen.getByRole("region", { name: "Qualified" })).toBeVisible();
    expect(screen.queryByRole("article", { name: "Shop 1" })).toBeNull();
  });

  it("compares across pages, then filters the whole pool without loading thousands of rows", async () => {
    const { user } = setup({ activeRun });
    await user.click(screen.getByRole("button", { name: "Qualified 50" }));
    await user.click(await screen.findByRole("checkbox", { name: "Select Shop 11" }));
    await user.click(screen.getByRole("button", { name: "Next page" }));
    await user.click(await screen.findByRole("checkbox", { name: "Select Shop 26" }));
    await user.click(screen.getByRole("button", { name: "Compare two" }));
    expect(screen.getByRole("article", { name: "Shop 11" })).toBeVisible();
    expect(screen.getByRole("article", { name: "Shop 26" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Clear" }));
    await user.click(screen.getByRole("button", { name: "Discovered 10,000" }));
    expect(await screen.findByRole("checkbox", { name: "Select Shop 25" })).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: "Select Shop 26" })).toBeNull();
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "Shop 9999" } });
    expect(await screen.findByRole("article", { name: "Shop 9999" })).toBeVisible();
    expect(api.getSearchPage).toHaveBeenLastCalledWith(
      "run-1",
      expect.objectContaining({ filter: "Shop 9999", view: "all", limit: 25, offset: 0 })
    );
  });

  it("separates related totals and leaves pending US coverage gaps out of import state", async () => {
    const { user } = setup({ activeRun });
    await screen.findByRole("article", { name: "Shop 1" });
    expect(screen.getByRole("region", { name: "Search results" })).toHaveAttribute(
      "data-importing",
      "false"
    );
    await user.click(screen.getByText(/Source coverage/));
    expect(screen.getByText(/Retry soon/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Related markets · 260" }));
    expect(await screen.findByRole("article", { name: "Electrician 1" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Qualified 3" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Original markets" }));
    await user.click(screen.getByRole("button", { name: "Checked 720" }));
    expect(await screen.findByRole("article", { name: "Shop 1" })).toBeVisible();
    expect(api.getSearchPage).toHaveBeenLastCalledWith(
      "run-1",
      expect.objectContaining({ audience: "original", view: "checked" })
    );
  });

  it("pins the selected company through a rerank and waits for explicit resume", async () => {
    const onPause = vi.fn(async () => {});
    const onResume = vi.fn(async () => {});
    const { user, update } = setup({
      activeRun: { ...activeRun, status: "running" },
      onPause,
      onResume
    });
    await user.click(await screen.findByRole("button", { name: /^Shop 3 ·/ }));
    await user.click(screen.getByRole("button", { name: "Pause search" }));
    expect(onPause).toHaveBeenCalledOnce();
    const paused = { ...activeRun, status: "paused" as const, accounts: [withClaim("Other")] };
    vi.mocked(api.getSearchPage).mockResolvedValueOnce(paused);
    update({ activeRun: paused });
    await screen.findByText("Other");
    expect(screen.getByRole("article", { name: "Shop 3" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Return to list" })).toBeVisible();
    expect(onResume).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Resume search" }));
    expect(onResume).toHaveBeenCalledOnce();
  });
});
