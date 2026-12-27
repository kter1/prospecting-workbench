import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import App from "./App";
import { api } from "./api";
import type { Account, DraftReadiness, ProspectPackage, ResearchJob } from "./types";
import { workspace } from "./workspace";

vi.mock("./api", () => ({
  isDesktopRuntime: true,
  api: {
    bootstrap: vi.fn(),
    getProspectPackage: vi.fn(),
    listAccounts: vi.fn(),
    researchAccount: vi.fn(),
    setSuppression: vi.fn(),
    getDraftReadiness: vi.fn(),
    startDraftGeneration: vi.fn()
  }
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

it("keeps the visible account aligned with the target of Do not contact after a late refresh", async () => {
  const user = userEvent.setup();
  const accounts: Account[] = ["A", "B"].map((id) => ({
    id,
    name: `Company ${id}`,
    status: "researched",
    createdAt: "2026-01-01",
    savedAt: "2026-01-01"
  }));
  function pkg(id: string): ProspectPackage {
    return {
      account: accounts.find((a) => a.id === id)!,
      people: [],
      contacts: [],
      signals: [],
      evidence: [],
      suppressed: false
    };
  }
  vi.mocked(api.bootstrap).mockResolvedValue({
    accounts,
    pendingJobs: 0,
    dueForDailyScan: false,
    sourceCapabilities: [],
    searchRuns: []
  });
  vi.mocked(api.listAccounts).mockResolvedValue(accounts);
  vi.mocked(api.getProspectPackage).mockImplementation(async (id) => pkg(id));
  vi.mocked(api.setSuppression).mockImplementation(async (id) => pkg(id));
  let resolveA!: (p: ProspectPackage) => void;
  vi.mocked(api.researchAccount).mockImplementation(
    () =>
      new Promise((resolve) => {
        resolveA = resolve;
      })
  );

  render(<App />);
  await user.click(screen.getByRole("button", { name: "Prospects" }));
  await screen.findByRole("heading", { name: "Company A" });
  await user.click(screen.getByRole("button", { name: "Refresh public evidence" }));
  expect(api.researchAccount).toHaveBeenCalledWith("A");
  await user.click(screen.getByRole("button", { name: /^Company B/ }));
  await screen.findByRole("heading", { name: "Company B" });
  await act(async () => {
    resolveA(pkg("A"));
  });
  await screen.findByText("Public evidence refreshed.");
  const visibleName = screen.getByRole("heading", { level: 2 }).textContent;
  const highlighted = document.querySelector(".account-row.selected strong")?.textContent;
  await user.click(screen.getByRole("button", { name: "Do not contact" }));
  const request = vi.mocked(api.setSuppression).mock.calls[0];
  expect(request).toEqual(["B", true]);
  expect(visibleName).toBe(highlighted);
});

it("pins a library draft to the reviewed search through readiness and generation", async () => {
  const pkg: ProspectPackage = {
    account: {
      id: "oak",
      name: "Oak",
      domain: "oak.example",
      createdAt: "2026-01-01",
      savedAt: "2026-01-01",
      status: "qualified"
    },
    people: [],
    signals: [],
    suppressed: false,
    contacts: [
      {
        id: "role",
        accountId: "oak",
        kind: "role_email",
        value: "office@oak.example",
        confidence: "high",
        evidenceId: "contact"
      }
    ],
    evidence: [
      {
        id: "contact",
        accountId: "oak",
        sourceKind: "company_page",
        sourceUrl: "https://oak.example/contact",
        title: "Contact",
        excerpt: "Business contact",
        retrievedAt: new Date().toISOString(),
        contentHash: "new",
        confidence: "high",
        qualityFlags: [],
        freshness: "fresh"
      }
    ],
    discoveryContext: {
      searchRunId: "approved",
      state: "qualified",
      resultTier: "strong",
      discoverySource: "Company page",
      query: "Find companies",
      discoveryReason: "Published contact",
      rejectionReasons: [],
      matchedFeatures: [],
      evidenceConfidence: "high"
    }
  };
  vi.mocked(api.bootstrap).mockResolvedValue({
    accounts: [pkg.account],
    pendingJobs: 0,
    dueForDailyScan: false,
    sourceCapabilities: [],
    searchRuns: []
  });
  vi.mocked(api.getProspectPackage).mockResolvedValue(pkg);
  const detail = vi.spyOn(workspace, "detail").mockResolvedValue({
    package: pkg,
    notes: { decision: "", note: "", paused: false, reason: "" },
    contacted: false,
    priorContact: false,
    blockedElsewhere: false,
    history: [],
    token: "v1",
    tv: false
  });
  vi.mocked(api.getDraftReadiness).mockResolvedValue({
    missingFields: [] as DraftReadiness["missingFields"],
    blockers: [] as string[],
    ready: true
  } as DraftReadiness);
  vi.mocked(api.startDraftGeneration).mockResolvedValue({
    id: "job",
    status: "failed"
  } as ResearchJob);
  try {
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "Prospects" }));
    await screen.findByRole("region", { name: "Prepare outreach" });
    fireEvent.click(screen.getByRole("button", { name: "Generate with Ollama" }));
    await waitFor(() =>
      expect(api.startDraftGeneration).toHaveBeenCalledWith(
        expect.objectContaining({ accountId: "oak", searchRunId: "approved" })
      )
    );
    expect(api.getDraftReadiness).toHaveBeenCalledWith("oak", "approved");
    expect(detail).toHaveBeenCalledWith("oak", "approved");
  } finally {
    detail.mockRestore();
  }
});
