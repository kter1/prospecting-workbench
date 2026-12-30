import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { SalesPlay } from "../types";
import { SalesPlayEditor } from "./SalesPlayEditor";

it("keeps a local offer edit through dashboard refreshes and applies an explicit proposal", () => {
  const saved: SalesPlay = {
    id: "active",
    name: "My offer",
    offer: "Saved",
    icpIndustries: [],
    companySizes: [],
    targetPersonas: [],
    exclusions: [],
    proofPoints: [],
    tone: "",
    cta: "",
    senderName: "",
    senderCompany: "",
    postalAddress: "",
    optOutText: "",
    approved: true
  };
  const editor = (initial: SalesPlay) => (
    <SalesPlayEditor
      initial={initial}
      busy={false}
      proposing={false}
      onPropose={vi.fn()}
      onSave={vi.fn()}
    />
  );
  const { rerender } = render(editor(saved));
  const field = screen.getByLabelText("What are you offering?");
  fireEvent.change(field, { target: { value: "Work in progress" } });
  rerender(editor({ ...saved, companySizes: [] }));
  expect(field).toHaveValue("Work in progress");
  rerender(editor({ ...saved, approved: false, offer: "Proposed offer" }));
  expect(field).toHaveValue("Proposed offer");
  rerender(editor({ ...saved }));
  expect(field).toHaveValue("Proposed offer");
});
