import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProspectsView } from "./ProspectsView";

describe("ProspectsView", () => {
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
});
