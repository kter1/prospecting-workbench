import { invoke as desktopInvoke } from "@tauri-apps/api/core";
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { type Inbox, invoke, projectId, workspace } from "../workspace";
import { TodayView } from "./TodayView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => undefined) }));

it("always uses the current project and pins review and copy to a specific search", async () => {
  await invoke("bootstrap_app", { projectId: "unrelated" });
  expect(desktopInvoke).toHaveBeenCalledWith("bootstrap_app", { projectId });
  await workspace.validate("account", "run", "token", "artifact");
  expect(desktopInvoke).toHaveBeenCalledWith("validate_outreach", {
    projectId,
    accountId: "account",
    runId: "run",
    token: "token",
    draftId: "artifact"
  });
  await workspace.schedule("approved", 0, true);
  expect(desktopInvoke).toHaveBeenCalledWith("set_schedule", {
    projectId,
    briefId: "approved",
    intervalHours: 0,
    watchEnabled: true
  });
});

it("keeps follow-ups separate from changes, opens the cited run and dismisses just one change", () => {
  const onOpen = vi.fn(),
    onSearch = vi.fn(),
    onRead = vi.fn();
  const data: Inbox = {
    activity: [
      {
        id: "event",
        accountId: "company",
        name: "Oak Studio",
        detail: "Published guidelines",
        runId: "run",
        at: "2026-05-10"
      }
    ],
    due: [
      { id: "due", accountId: "trade", name: "Linden HVAC", detail: "Follow up", at: "2026-05-12" }
    ],
    schedules: [
      {
        briefId: "search",
        query: "TV production companies",
        runId: "run",
        intervalHours: 0,
        watchEnabled: false
      }
    ],
    passes: []
  };
  render(
    <TodayView
      data={data}
      onOpen={onOpen}
      onSearch={onSearch}
      onRead={onRead}
      onDiscover={vi.fn()}
    />
  );
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  click("Linden HVAC");
  expect(onOpen).toHaveBeenCalledWith("trade", undefined);
  click("Oak Studio");
  expect(onOpen).toHaveBeenCalledWith("company", "run");
  expect(onRead).not.toHaveBeenCalled();
  click("Dismiss");
  expect(onRead).toHaveBeenCalledWith("event");
  click("TV production companies");
  expect(onSearch).toHaveBeenCalledWith("run");
  expect(screen.getByText(/Discovery on request.*Watchlist paused/)).toBeVisible();
});
