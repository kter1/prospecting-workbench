import { invoke as desktopInvoke } from "@tauri-apps/api/core";
import type { AccountSeed, ProspectPackage, SearchBrief, SearchRun } from "./types";

export const nativeWorkspace = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
const projectKey = "prospector.activeProject";
export const projectId = window.localStorage.getItem(projectKey) || "default";

// A webview keeps a fixed project for its lifetime. In-flight replies can only
// update that project's React tree, even when another project is selected.
export function switchProject(id: string) {
  window.localStorage.setItem(projectKey, id);
  window.location.reload();
}
export function invoke<T>(command: string, args: Record<string, unknown> = {}) {
  return desktopInvoke<T>(command, { ...args, projectId });
}
export type ProjectInfo = { id: string; name: string };
export type Notes = {
  runId?: string;
  note: string;
  decision: string;
  reason: string;
  followUp?: string | null;
  paused: boolean;
};
export type Detail = {
  primaryContactId?: string;
  usableContacts?: Record<string, string[]>;
  package?: ProspectPackage;
  notes: Notes;
  priorContact: boolean;
  blockedElsewhere: boolean;
  history: [string, string][];
  nextCheckAt?: string;
  draftBlocker?: string;
  contacted: boolean;
  token: string;
  tv: boolean;
  routeBlocker?: string;
};
type Entry = {
  id: string;
  accountId: string;
  name: string;
  detail: string;
  runId?: string;
  at: string;
};
export type Schedule = {
  briefId: string;
  intervalHours: number;
  watchEnabled: boolean;
  nextRunAt?: string;
  nextCheckAt?: string;
  runId: string;
  query: string;
};
export type Inbox = {
  activity: Entry[];
  due: Entry[];
  schedules: Schedule[];
  passes: [string, number][];
};
export const workspace = {
  list: () => invoke<ProjectInfo[]>("list_projects"),
  save: (name: string, id?: string) => invoke<ProjectInfo>("save_project", { name, id }),
  runDue: () => invoke<void>("run_due"),
  inbox: () => invoke<Inbox>("inbox"),
  read: (id: string) => invoke<void>("read_activity", { id }),
  detail: (accountId: string, runId?: string) =>
    invoke<Detail>("prospect_detail", { accountId, runId }),
  notes: (accountId: string, notes: Notes) => invoke<void>("save_notes", { accountId, notes }),
  validate: (accountId: string, runId: string | undefined, token: string, draftId?: string) =>
    invoke<void>("validate_outreach", { accountId, runId, token, draftId }),
  schedule: (briefId: string, intervalHours: number, watchEnabled: boolean) =>
    invoke<void>("set_schedule", { briefId, intervalHours, watchEnabled }),
  resume: (runId: string) => invoke<SearchRun>("resume_search", { runId }),
  import: (brief: SearchBrief, seeds: AccountSeed[]) =>
    invoke<SearchRun>("import_for_search", { brief, seeds })
};
