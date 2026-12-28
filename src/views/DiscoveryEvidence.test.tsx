import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FitFeature, ProspectPackage, SearchRunAccount } from "../types";
import { type Detail, workspace } from "../workspace";
import { DiscoveryEvidence } from "./DiscoveryEvidence";

vi.mock("../api", () => ({ isDesktopRuntime: true }));

function feature(ruleId: string, label: string, source: string, points = 25): FitFeature {
  return {
    ruleId,
    label,
    component: "signal",
    value: "present",
    evidenceIds: [source],
    pointsAwarded: points,
    confidence: "high"
  };
}

function fixture(tv = false) {
  const features = tv
    ? [
        feature("tv_queries", "Open queries", "claim"),
        feature("tv_format", "Includes television", "duplicate"),
        feature("tv_route", "Written query via queries@company.example", "route"),
        {
          ...feature("tv_body_guidance", "Include a logline in the body.", "route"),
          component: "policy"
        }
      ]
    : [
        feature("call_first", "Phone bookings", "booking", 35),
        feature("after_hours", "After-hours service", "claim", 55)
      ];
  const item: SearchRunAccount = {
    account: {
      id: "company",
      name: "Company",
      domain: "company.example",
      createdAt: "2026-12-01",
      status: "qualified"
    },
    discoverySource: "Directory",
    discoveryReason: "Directory candidate",
    resultTier: "strong",
    evidenceConfidence: "high",
    rejectionReasons: [],
    matchedFeatures: features,
    state: "qualified"
  };
  const claim = tv ? "We accept television queries." : "24/7 repairs are available.";
  const data: ProspectPackage = {
    account: item.account,
    suppressed: false,
    signals: [],
    people: [],
    evidence: Object.entries({
      claim,
      duplicate: claim,
      booking: "Book by phone.",
      route: tv
        ? "Send a logline to queries@company.example."
        : "Contact our office at office@company.example."
    }).map(([id, excerpt]) => ({
      id,
      excerpt,
      accountId: "company",
      title: "Official site",
      sourceKind: "company_page",
      sourceUrl: "https://company.example/contact",
      retrievedAt: new Date().toISOString(),
      freshness: "fresh",
      qualityFlags: [],
      confidence: "high",
      contentHash: id
    })),
    contacts: [
      {
        id: "office",
        value: "office@company.example",
        kind: "role_email",
        accountId: "company",
        evidenceId: "route",
        confidence: "high"
      }
    ],
    discoveryContext: { ...item, query: tv ? "TV queries" : "Plumbers", searchRunId: "run" }
  };
  const detail: Detail = {
    package: data,
    tv,
    blockedElsewhere: false,
    history: [],
    priorContact: false,
    token: "v1",
    contacted: false,
    notes: { note: "", decision: "", reason: "", paused: false }
  };
  const show = () => {
    vi.spyOn(workspace, "detail").mockResolvedValue(detail);
    render(
      <DiscoveryEvidence item={item} tv={tv} running={false} runId="run" onOpenAccount={vi.fn()} />
    );
  };
  return { item, data, detail, show };
}

describe("Discovery evidence", () => {
  afterEach(() => vi.restoreAllMocks());

  it("leads with the strongest cited signal and a relevant question, keeping other evidence available", async () => {
    fixture().show();
    expect(await screen.findByText("24/7 repairs are available.")).toBeVisible();
    expect(workspace.detail).toHaveBeenCalledWith("company", "run");
    expect(screen.getByText("Book by phone.")).not.toBeVisible();
    expect(screen.getByText("Directory candidate")).not.toBeVisible();
    expect(screen.getByText(/How do you handle urgent calls/)).toBeVisible();
    fireEvent.click(screen.getByText("Email · office@company.example"));
    expect(screen.getByText("Contact our office at office@company.example.")).toBeVisible();
  });

  it("groups identical TV citations and presents the official query channel without a general email", async () => {
    fixture(true).show();
    expect(await screen.findByText("The producer invites television queries.")).toBeVisible();
    expect(screen.getAllByText("We accept television queries.")).toHaveLength(1);
    expect(screen.getByText("Include a logline in the body.")).toBeVisible();
    expect(screen.getByText("Written query via queries@company.example")).toBeVisible();
    expect(screen.queryByText(/office@company.example/)).toBeNull();
    expect(screen.getAllByText("Send a logline to queries@company.example.")).toHaveLength(1);
  });

  it("withholds TV instructions and contact details after seven days even when the citation still says fresh", async () => {
    const { data, show } = fixture(true);
    data.evidence[0].retrievedAt = new Date(Date.now() - 8 * 86400000).toISOString();
    show();
    expect(await screen.findByText(/Refresh before outreach/)).toBeVisible();
    expect(
      screen.queryByText(/queries@company.example|Include a logline|Ready to review/)
    ).toBeNull();
  });

  it.each(["blockedElsewhere", "passed", "unrelated", "withdrawn"])(
    "does not offer a route or conversation starter for %s contacts",
    async (condition) => {
      const { detail, data, show } = fixture();
      if (condition === "blockedElsewhere") detail.blockedElsewhere = true;
      if (condition === "passed") detail.notes.decision = "pass";
      if (condition === "unrelated") data.evidence[3].sourceUrl = "https://other.example/";
      if (condition === "withdrawn") data.evidence[3].freshness = "stale";
      show();
      await screen.findByText("24/7 repairs are available.");
      expect(
        screen.queryByText(/office@company.example|Question to ask|Ready to review/)
      ).toBeNull();
    }
  );

  it("allows an unknown optional headcount with no invented citation", async () => {
    const { item, show } = fixture();
    item.matchedFeatures.push({
      ...feature("company_size", "Unknown size", "", 0),
      component: "icp",
      value: "unknown",
      evidenceIds: []
    });
    show();
    expect(await screen.findByText("Email · office@company.example")).toBeVisible();
  });

  it("distinguishes a qualified candidate outside the shortlist from missing evidence", async () => {
    const { item, detail, show } = fixture();
    item.resultTier = "near_match";
    item.score = 78;
    item.assessment = {
      total: 78,
      icpFit: 80,
      signalRelevance: 90,
      personaFit: 0,
      evidenceContactability: 100,
      hardGates: [
        { label: "Published business contact", status: "pass", reason: "Contact confirmed." }
      ],
      reasons: [{ text: "24/7 repairs", evidenceIds: ["claim"] }]
    };
    detail.routeBlocker = "Required evidence is missing.";
    show();
    expect(await screen.findByText(/Required evidence is missing/)).toBeVisible();
    expect(screen.queryByText(/office@company.example/)).toBeNull();
  });

  it.each([true, false])(
    "allows review of a qualified rank 11 with current citations (TV %s)",
    async (tv) => {
      const { item, data, show } = fixture(tv);
      const tier = { resultTier: "near_match" as const, rank: 11, score: 88 };
      Object.assign(item, tier);
      Object.assign(data.discoveryContext!, tier);
      show();
      expect(await screen.findByText(/Ready to review · Rank 11/)).toBeVisible();
      expect(
        screen.getByText(
          tv ? "Written query via queries@company.example" : "Email · office@company.example"
        )
      ).toBeVisible();
      expect(screen.getByRole("button", { name: "Open prospect" })).toBeVisible();
    }
  );

  it.each(["expired", "suppression", "withdrawn", "failed gate", "unqualified"])(
    "withholds rank 11 TV instructions when held for %s",
    async (hold) => {
      const { item, data, detail, show } = fixture(true);
      item.rank = 11;
      item.resultTier = "near_match";
      const context = data.discoveryContext!;
      context.rank = 11;
      context.resultTier = "near_match";
      if (hold === "expired")
        data.evidence[3].retrievedAt = new Date(Date.now() - 8 * 86400000).toISOString();
      if (hold === "suppression") detail.blockedElsewhere = true;
      if (hold === "withdrawn") data.evidence[0].qualityFlags.push("stale");
      if (hold === "failed gate") detail.routeBlocker = "The route is no longer available.";
      if (hold === "unqualified") context.state = "needs_review";
      show();
      await screen.findByText("Next check");
      expect(
        screen.queryByText(/Ready to review|queries@company.example|Include a logline/)
      ).toBeNull();
    }
  );

  it("rejects an otherwise actionable package returned for another run", async () => {
    const { data, show } = fixture();
    if (data.discoveryContext) data.discoveryContext.searchRunId = "wrong";
    show();
    expect(await screen.findByRole("alert")).toHaveTextContent("different prospect or search");
    expect(screen.queryByText(/office@company.example|24\/7 repairs are available/)).toBeNull();
  });
});

describe("Seller corrections", () => {
  afterEach(() => vi.restoreAllMocks());
  it("previews the named office and binds confirmation to the reviewed version", async () => {
    const { item, detail } = fixture();
    vi.spyOn(workspace, "detail").mockResolvedValue(detail);
    vi.spyOn(workspace, "previewReview").mockResolvedValue({
      token: "revision2",
      effect: "Check the local number",
      locations: [{ id: "company", name: "Office 1", location: "Albany" }]
    });
    vi.spyOn(workspace, "applyReview").mockResolvedValue({ changed: [item] });
    const update = vi.fn();
    render(
      <DiscoveryEvidence
        item={item}
        tv={false}
        running={false}
        runId="run"
        onOpenAccount={vi.fn()}
        onReview={update}
      />
    );
    fireEvent.click(await screen.findByText("Wrong office"));
    expect(await screen.findByText("Office 1 · Albany")).toBeVisible();
    expect(workspace.applyReview).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Apply correction"));
    await screen.findByText("Wrong office");
    expect(workspace.applyReview).toHaveBeenCalledWith(
      "run",
      ["company"],
      "wrong_office",
      "revision2"
    );
    expect(update).toHaveBeenCalledWith([item]);
  });
  it("does not export a superseded decision", async () => {
    const { detail, show } = fixture();
    const save = vi
      .spyOn(workspace, "exportUsable")
      .mockRejectedValue(new Error("Evidence withdrawn"));
    show();
    const exportButton = await screen.findByText("Export verified contact");
    vi.mocked(workspace.detail).mockResolvedValue({ ...detail, routeBlocker: "Withdrawn" });
    fireEvent.click(exportButton);
    expect(await screen.findByRole("alert")).toHaveTextContent("Evidence withdrawn");
    expect(save).toHaveBeenCalledWith("run", "company", "v1");
    expect(screen.queryByText("Export verified contact")).toBeNull();
  });
});
