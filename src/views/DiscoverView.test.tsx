import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { describe, expect, it, vi } from "vitest";
import { buildBrowserPreviewBrief } from "../lib/search";
import type { SearchRun, SearchRunAccount } from "../types";
import { DiscoverView } from "./DiscoverView";

const QUERY = "I sell payroll and shift scheduling software to restaurants with hourly staff";

function candidate(
  name: string,
  resultTier: SearchRunAccount["resultTier"],
  score: number
): SearchRunAccount {
  return {
    account: { id: name, name, status: "researched", createdAt: "2026-01-01T00:00:00Z" },
    state: resultTier === "strong" ? "qualified" : "needs_review",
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
  render(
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
    />
  );
  return { ...handlers, user: userEvent.setup() };
}

const description = () => screen.getByRole("textbox", { name: "What you sell and who buys it" });

describe("DiscoverView", () => {
  it("shows a plan for review and runs nothing until the user starts it", async () => {
    const { onInterpret, onStart, user } = setup();
    await user.type(description(), QUERY);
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
    await user.type(description(), QUERY);
    await user.click(screen.getByRole("button", { name: "Build search plan" }));

    expect(onInterpret).not.toHaveBeenCalled();
    expect(screen.getByText(/Another automatic search is still running/)).toBeInTheDocument();
  });

  it("separates strong matches from near matches and hides exclusions behind a disclosure", () => {
    setup({
      activeRun: run({
        accounts: [
          candidate("Lone Star Grill", "strong", 82),
          candidate("Bluebonnet Diner", "near_match", 61),
          candidate("Closed Cafe", "excluded", 10)
        ]
      })
    });

    const strong = screen.getByRole("heading", { name: "Strong Matches" }).closest("section");
    const near = screen.getByRole("heading", { name: "Near Matches" }).closest("section");
    expect(within(strong as HTMLElement).getByText("Lone Star Grill")).toBeInTheDocument();
    expect(within(strong as HTMLElement).queryByText("Bluebonnet Diner")).toBeNull();
    expect(within(near as HTMLElement).getByText("Bluebonnet Diner")).toBeInTheDocument();
    expect(screen.getByText("Excluded or failed diagnostics (1)")).toBeInTheDocument();
    expect(screen.getByText("Finished in 1m 5s")).toBeInTheDocument();
  });

  it("opens a candidate in the context of the run that found it", async () => {
    const { onOpenAccount, user } = setup({
      activeRun: run({ accounts: [candidate("Lone Star Grill", "strong", 82)] })
    });
    await user.click(screen.getByRole("heading", { name: "Lone Star Grill" }));
    expect(onOpenAccount).toHaveBeenCalledWith("Lone Star Grill", "run-1");
  });

  it("says plainly when a finished run found nothing", () => {
    setup({ activeRun: run({ candidateCount: 0, strongCount: 0, nearMatchCount: 0 }) });
    expect(screen.getByText(/No automatic candidates were returned/)).toBeInTheDocument();
  });
});
