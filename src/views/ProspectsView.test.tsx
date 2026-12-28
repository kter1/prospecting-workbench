import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isDesktopRuntime } from "../api";
import { openExternal } from "../lib/external";
import type { ProspectPackage } from "../types";
import { type Detail, workspace } from "../workspace";
import { outreachState } from "./ProspectOutreach";
import { ProspectsView } from "./ProspectsView";

vi.mock("../api", () => ({ isDesktopRuntime: true }));
vi.mock("../lib/external", () => ({ openExternal: vi.fn() }));
vi.mock("../workspace", () => ({
  workspace: { detail: vi.fn(), notes: vi.fn(), validate: vi.fn() }
}));

function prospect(id = "oak"): ProspectPackage {
  return {
    account: {
      id,
      name: id,
      domain: "studio.example",
      createdAt: "2026-01-01",
      savedAt: "2026-01-02",
      status: "qualified"
    },
    suppressed: false,
    people: [],
    signals: [],
    evidence: ["claim", "route"].map((key) => ({
      id: key,
      accountId: id,
      sourceKind: "company_page",
      sourceUrl: "https://studio.example/contact",
      title: key,
      excerpt: `${key} for ${id}`,
      retrievedAt: new Date().toISOString(),
      contentHash: key,
      confidence: "high",
      freshness: "fresh",
      qualityFlags: []
    })),
    contacts: [
      {
        id: "contact",
        accountId: id,
        evidenceId: "route",
        kind: "role_email",
        value: "office@studio.example",
        confidence: "high"
      }
    ],
    draft: {
      id: "draft1",
      subject: "Opening hours",
      body: "What are your opening hours?",
      kind: "initial",
      modelTag: "local",
      modelDigest: "d",
      promptVersion: "v",
      createdAt: "2026-01-04",
      verified: true,
      claimEvidence: [{ claim: "Opening hours", evidenceIds: ["claim"] }]
    },
    discoveryContext: {
      searchRunId: "run-1",
      query: "Find businesses",
      discoverySource: "Public record",
      discoveryReason: "Official site",
      state: "qualified",
      rejectionReasons: [],
      matchedFeatures: [],
      evidenceConfidence: "high",
      resultTier: "strong"
    }
  };
}
function review(overrides: Partial<Detail> = {}): Detail {
  return {
    package: prospect(),
    notes: { note: "", decision: "", reason: "", paused: false },
    token: "version-1",
    tv: false,
    history: [],
    contacted: false,
    blockedElsewhere: false,
    priorContact: false,
    ...overrides
  };
}
const copy = vi.fn();
function setup(selected = prospect(), overrides: Partial<Detail> = {}) {
  vi.mocked(workspace.detail).mockResolvedValue(review({ package: selected, ...overrides }));
  const props = {
    accounts: [selected.account, prospect("elm").account],
    selected,
    selectedId: selected.account.id,
    runId: "run-1",
    onRefresh: vi.fn(async () => undefined),
    onError: vi.fn(),
    requestConfirm: vi.fn(),
    onSelect: vi.fn(),
    onLibraryAction: vi.fn(),
    onPermanentDelete: vi.fn(),
    onResearch: vi.fn(),
    onGenerate: vi.fn(),
    onOutcome: vi.fn(),
    onSuppress: vi.fn()
  };
  const { rerender } = render(<ProspectsView {...props} />);
  return {
    ...props,
    update: (changes: Partial<typeof props>) => rerender(<ProspectsView {...props} {...changes} />)
  };
}
const button = (name: string) => screen.getByRole("button", { name });
const approve = () => fireEvent.click(screen.getByRole("checkbox", { name: /I reviewed/ }));
const loaded = () => screen.findByRole("region", { name: "Prospect review" });
beforeEach(() => {
  vi.mocked(workspace.notes).mockResolvedValue(undefined);
  vi.mocked(workspace.validate).mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText: copy } });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

it("keeps map numbers out of outreach until the company confirms them", () => {
  const selected = prospect();
  const source = selected.evidence[1];
  selected.contacts[0].kind = "company_main";
  selected.contacts[0].value = "+12125550100";
  source.sourceKind = "openstreetmap_record";
  source.sourceUrl = "https://www.openstreetmap.org/node/1";
  expect(outreachState(selected).routes).toHaveLength(0);
  source.sourceKind = "contact_record";
  source.sourceUrl = "https://studio.example/contact";
  expect(outreachState(selected).routes).toHaveLength(1);
});

describe("ProspectsView", () => {
  it("opens a deep result inside a bounded library page and limits bulk selection to visible rows", async () => {
    const { update, selected, onLibraryAction } = setup();
    const accounts = Array.from({ length: 2000 }, (_, index) => ({
      ...selected.account,
      id: String(index),
      name: `Firm ${index}`
    }));
    accounts.push(selected.account);
    update({ accounts });
    await loaded();
    expect(button("Select oak")).toBeVisible();
    expect(screen.getByText("2001–2001 of 2,001")).toBeVisible();
    fireEvent.click(button("Previous prospects"));
    expect(button("Select Firm 1999")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Select Firm 0" })).toBeNull();
    fireEvent.click(button("Select all visible"));
    fireEvent.click(button("Favorite"));
    expect(onLibraryAction).toHaveBeenCalledWith(
      accounts.slice(1975, 2000).map((account) => account.id),
      "favorite"
    );
    fireEvent.change(screen.getByRole("searchbox", { name: "Filter prospects" }), {
      target: { value: "Firm 1450" }
    });
    expect(button("Select Firm 1450")).toBeVisible();
  });

  it("explains how to begin when there are no prospects", () => {
    render(
      <ProspectsView
        accounts={[]}
        onError={vi.fn()}
        requestConfirm={vi.fn()}
        onSelect={vi.fn()}
        onLibraryAction={vi.fn()}
        onPermanentDelete={vi.fn()}
        onResearch={vi.fn()}
        onGenerate={vi.fn()}
        onOutcome={vi.fn()}
        onSuppress={vi.fn()}
      />
    );
    expect(screen.getByText("No prospect data")).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { name: "Start with companies you already understand." })
    ).toBeInTheDocument();
  });

  it("hides stale account and run actions immediately while the next record loads", async () => {
    const { update } = setup();
    await loaded();
    expect(screen.getByRole("heading", { name: "oak" })).toBeVisible();
    update({ selectedId: "elm" });
    expect(screen.queryByRole("button", { name: "Refresh public evidence" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy email" })).toBeNull();
    update({ runId: "run-2" });
    expect(screen.queryByRole("button", { name: "Do not contact" })).toBeNull();
    expect(workspace.detail).toHaveBeenCalledOnce();
  });
  it("guards desktop commands when rendering a browser preview", async () => {
    const api = await import("../api");
    Object.defineProperty(api, "isDesktopRuntime", { value: false, configurable: true });
    try {
      expect(isDesktopRuntime).toBe(false);
      setup();
      expect(workspace.detail).not.toHaveBeenCalled();
      expect(button("Generate with Ollama")).toBeDisabled();
    } finally {
      Object.defineProperty(api, "isDesktopRuntime", { value: true, configurable: true });
    }
  });
  it("saves a pass and its private reason, then refreshes Today", async () => {
    const { onRefresh } = setup();
    await loaded();
    expect(screen.queryByLabelText("Follow-up date")).toBeNull();
    expect(screen.queryByText("Draft follow-up")).toBeNull();
    fireEvent.change(screen.getByLabelText("Private notes"), {
      target: { value: "Check eligibility." }
    });
    fireEvent.click(button("Pass"));
    fireEvent.change(screen.getByRole("textbox", { name: /Reason for passing/ }), {
      target: { value: " Outside market " }
    });
    vi.mocked(workspace.detail).mockResolvedValue(
      review({
        notes: {
          decision: "pass",
          note: "Check eligibility.",
          reason: "Outside market",
          paused: false
        }
      })
    );
    fireEvent.click(button("Save review"));
    expect(await screen.findByText(/Reopen this passed prospect/)).toBeVisible();
    expect(workspace.notes).toHaveBeenCalledWith("oak", {
      runId: "run-1",
      decision: "pass",
      reason: "Outside market",
      note: "Check eligibility.",
      paused: false,
      followUp: null
    });
    expect(onRefresh).toHaveBeenCalledOnce();
    expect(screen.queryByDisplayValue(/What are your opening hours/)).toBeNull();
  });
  it("shows prior contact, follow-up, pause and history, even without a prior draft", async () => {
    const { onGenerate } = setup(
      { ...prospect(), draft: undefined, latestOutcome: "contacted" },
      { contacted: true, priorContact: true, history: [["contacted", "2026-04-10"]] }
    );
    await loaded();
    expect(screen.getByText(/Previous contact in another project/)).toBeVisible();
    fireEvent.click(screen.getByText(/Contact history/));
    expect(screen.getByText(/· contacted/)).toBeVisible();
    fireEvent.click(button("Draft follow-up"));
    expect(onGenerate).toHaveBeenCalledWith("follow_up");
    fireEvent.click(button("Worth pursuing"));
    fireEvent.click(screen.getByLabelText("Pause automatic rechecks"));
    fireEvent.change(screen.getByLabelText("Follow-up date"), { target: { value: "2027-04-09" } });
    fireEvent.click(button("Save review"));
    await waitFor(() => expect(workspace.detail).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(workspace.notes).toHaveBeenCalledWith(
        "oak",
        expect.objectContaining({ decision: "worth", paused: true, followUp: "2027-04-09" })
      )
    );
  });
  it("reviews rank 11 outside the shortlist and still requires approval before copy", async () => {
    const selected = prospect();
    selected.discoveryContext!.resultTier = "near_match";
    selected.discoveryContext!.rank = 11;
    setup(selected);
    await loaded();
    expect(screen.getByText("Qualified outside the shortlist")).toBeVisible();
    expect(button("Copy email")).toBeDisabled();
    approve();
    expect(button("Copy email")).toBeEnabled();
    expect(workspace.validate).not.toHaveBeenCalled();
  });

  it("withholds blocked drafts even if a stale artifact was marked verified", async () => {
    setup(prospect(), { draftBlocker: "The offer changed." });
    await loaded();
    expect(screen.getByText(/Previous draft blocked/)).toBeVisible();
    expect(screen.queryByDisplayValue(/What are your opening hours/)).toBeNull();
    expect(screen.getByText(/Manual starter · Unverified/)).toBeVisible();
  });
  it("does not expose old claims with missing support or suppressions from another project", async () => {
    const pkg = prospect();
    pkg.evidence = pkg.evidence.slice(1);
    const { update } = setup(pkg);
    await loaded();
    expect(screen.getByText(/unsupported claims/)).toBeVisible();
    expect(screen.queryByDisplayValue(/What are your opening hours/)).toBeNull();
    vi.mocked(workspace.detail).mockResolvedValue(review({ blockedElsewhere: true }));
    update({ selected: { ...pkg, latestOutcome: "contacted" } });
    expect(await screen.findByText(/Do not contact applies in another project/)).toBeVisible();
    expect(button("Generate with Ollama")).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Copy email" })).toBeNull();
  });
  it("shows exact claim support, resets review after edits and revalidates each copy", async () => {
    const { onOutcome } = setup();
    const area = within(await screen.findByRole("region", { name: "Prepare outreach" }));
    fireEvent.click(area.getByText("Original draft sources"));
    expect(area.getByText("claim for oak")).toBeVisible();
    expect(area.getByText("route for oak")).not.toBeVisible();
    expect(button("Copy email")).toBeDisabled();
    approve();
    fireEvent.change(screen.getByLabelText("Email body"), { target: { value: "My words" } });
    expect(screen.getByText(/Manual edits · Unverified/)).toBeVisible();
    expect(button("Copy email")).toBeDisabled();
    approve();
    fireEvent.click(button("Copy email"));
    await waitFor(() => expect(copy).toHaveBeenCalledWith("Subject: Opening hours\n\nMy words"));
    expect(workspace.validate).toHaveBeenCalledWith("oak", "run-1", "version-1", "draft1");
    vi.mocked(workspace.validate).mockRejectedValueOnce(new Error("Evidence changed"));
    fireEvent.click(button("Copy email"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Evidence changed");
    expect(copy).toHaveBeenCalledOnce();
    expect(workspace.validate).toHaveBeenCalledTimes(2);
    expect(onOutcome).not.toHaveBeenCalled();
  });
  it("does not copy after navigating to another account during validation", async () => {
    let complete!: () => void;
    vi.mocked(workspace.validate).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          complete = resolve;
        })
    );
    const { update } = setup();
    await loaded();
    approve();
    fireEvent.click(button("Copy email"));
    update({ selectedId: "elm", selected: prospect("elm") });
    await act(async () => complete());
    expect(copy).not.toHaveBeenCalled();
  });
  it("uses only public business routes for manual calling without a model", async () => {
    const pkg = prospect();
    pkg.draft = undefined;
    pkg.contacts[0].kind = "company_main";
    pkg.contacts[0].value = "212-555-0123";
    setup(pkg);
    await loaded();
    expect(screen.queryByRole("button", { name: "Copy email" })).toBeNull();
    fireEvent.change(screen.getByLabelText("Call opener and questions"), {
      target: { value: "Is now a good time?" }
    });
    approve();
    fireEvent.click(button("Copy call notes"));
    await waitFor(() => expect(copy).toHaveBeenCalledWith("Is now a good time?"));
    expect(workspace.validate).toHaveBeenCalledWith("oak", "run-1", "version-1", undefined);
  });
  it("uses only the official TV form and blocks out-of-scope material", async () => {
    const pkg = prospect();
    pkg.draft = undefined;
    pkg.evidence[1].sourceKind = "tv_form";
    pkg.discoveryContext!.matchedFeatures = ["tv_queries", "tv_format", "tv_route"].map(
      (ruleId) => ({
        ruleId,
        label: ruleId,
        confidence: "high",
        pointsAwarded: 25,
        component: "signal",
        value: "present",
        evidenceIds: [ruleId === "tv_route" ? "route" : "claim"]
      })
    );
    setup(pkg, { tv: true });
    await loaded();
    expect(screen.getByText("Written query only")).toBeVisible();
    expect(screen.queryByText("office@studio.example")).toBeNull();
    fireEvent.click(button("Open official form ↗"));
    await waitFor(() =>
      expect(openExternal).toHaveBeenCalledWith(
        "https://studio.example/contact",
        expect.any(Function)
      )
    );
    fireEvent.change(screen.getByLabelText("Form text"), {
      target: { value: "My query includes a script." }
    });
    approve();
    expect(button("Copy form text")).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Form text"), {
      target: { value: "A query for your studio." }
    });
    approve();
    fireEvent.click(button("Copy form text"));
    await waitFor(() => expect(copy).toHaveBeenCalledWith("A query for your studio."));
    expect(workspace.validate).toHaveBeenCalledTimes(2);
  });
  it("withdraws a previous follow-up after a later decline", async () => {
    const selected = prospect();
    selected.draft!.kind = "follow_up";
    selected.latestOutcome = "not_interested";
    setup(selected, { contacted: true });
    await loaded();
    expect(screen.getByText(/latest outcome no longer supports/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Draft follow-up" })).toBeNull();
    expect(screen.queryByDisplayValue(/What are your opening hours/)).toBeNull();
  });
  it("opens a live result before the dashboard has listed the account", async () => {
    const { update } = setup();
    update({ accounts: [] });
    await loaded();
    expect(screen.getByRole("heading", { name: "oak" })).toBeVisible();
    expect(screen.getByRole("button", { name: /^oak studio/ })).toBeVisible();
  });
  it("pairs the displayed draft and contact with the latest review token", async () => {
    const next = prospect();
    next.contacts[0].value = "new@studio.example";
    next.draft!.body = "Updated question";
    next.draft!.id = "draft2";
    next.evidence[0].excerpt = "Updated public hours";
    setup(prospect(), { package: next, token: "version-2" });
    const area = within(await screen.findByRole("region", { name: "Prepare outreach" }));
    expect(area.getByText("new@studio.example")).toBeVisible();
    expect(area.getByDisplayValue("Updated question")).toBeVisible();
    fireEvent.click(area.getByText("Original draft sources"));
    expect(area.getByText("Updated public hours")).toBeVisible();
    approve();
    fireEvent.click(button("Copy email"));
    await waitFor(() =>
      expect(copy).toHaveBeenCalledWith("Subject: Opening hours\n\nUpdated question")
    );
    expect(workspace.validate).toHaveBeenCalledWith("oak", "run-1", "version-2", "draft2");
  });
  it.each([undefined, prospect("elm"), { ...prospect(), discoveryContext: undefined }])(
    "blocks outreach when the review is missing or belongs to a different selection",
    async (pkg) => {
      setup(prospect(), { package: pkg });
      expect(await screen.findByRole("alert")).toHaveTextContent(/company or search changed/);
      expect(screen.queryByRole("button", { name: "Copy email" })).toBeNull();
      expect(button("Generate with Ollama")).toBeDisabled();
    }
  );
});

it("holds a site-less phone as soon as a second citation expires or disappears", () => {
  const p = prospect();
  p.account.domain = undefined;
  p.contacts[0].kind = "company_main";
  p.contacts[0].value = "+13035550115";
  for (const ev of p.evidence) ev.sourceKind = "verified_phone_record";
  const detail = review({
    package: p,
    primaryContactId: "contact",
    usableContacts: { contact: ["claim", "route"] }
  });
  expect(outreachState(p, detail).routes[0]?.cited).toEqual(["claim", "route"]);
  p.evidence[0].qualityFlags = ["expires=2000-01-01T00:00:00Z"];
  expect(outreachState(p, detail).routes).toHaveLength(0);
  p.evidence[0].qualityFlags = [];
  detail.usableContacts = { contact: ["route", "route"] };
  expect(outreachState(p, detail).routes).toHaveLength(0);
});
