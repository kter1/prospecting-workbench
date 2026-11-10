import { listen } from "@tauri-apps/api/event";
import {
  isPermissionGranted,
  requestPermission,
  sendNotification
} from "@tauri-apps/plugin-notification";
import { useCallback, useEffect, useState } from "react";
import { api, isDesktopRuntime } from "./api";
import { Badge } from "./components/Badge";
import type { ConfirmRequest } from "./components/ConfirmDialog";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { DraftSetupDialog } from "./components/DraftSetupDialog";
import { GlobalDraftProgress, GlobalSearchProgress } from "./components/ProgressBanners";
import { parseSeedInput } from "./lib/csv";
import type {
  DashboardSnapshot,
  DraftGenerationRequest,
  DraftReadiness,
  LibraryAction,
  ProspectPackage,
  ResearchJob,
  SalesPlay,
  SearchRun,
  SearchRunProgress
} from "./types";
import { DiscoverView } from "./views/DiscoverView";
import { ProspectsView } from "./views/ProspectsView";
import { SalesPlayEditor } from "./views/SalesPlayEditor";
import { SettingsView } from "./views/SettingsView";

type View = "discover" | "prospects" | "setup";

const DEFAULT_PLAY: SalesPlay = {
  id: "active",
  name: "Founder-led outbound",
  offer: "",
  icpIndustries: [],
  companySizes: [],
  targetPersonas: [],
  exclusions: [],
  proofPoints: [],
  tone: "Concise, specific, and respectful",
  cta: "Ask for a short exploratory conversation",
  senderName: "",
  senderCompany: "",
  postalAddress: "",
  optOutText: "If this is not relevant, reply and I will not contact you again.",
  approved: false
};
function App() {
  const [view, setView] = useState<View>("discover");
  const [snapshot, setSnapshot] = useState<DashboardSnapshot>();
  const [selectedId, setSelectedId] = useState<string>();
  const [selected, setSelected] = useState<ProspectPackage>();
  const [busy, setBusy] = useState<string>();
  const [error, setError] = useState<string>();
  const [notice, setNotice] = useState<string>();
  const [activeRun, setActiveRun] = useState<SearchRun>();
  const [selectedRunId, setSelectedRunId] = useState<string>();
  const [activeDraftJob, setActiveDraftJob] = useState<ResearchJob>();
  const [draftSetup, setDraftSetup] = useState<{
    readiness: DraftReadiness;
    kind: "initial" | "follow_up";
  }>();
  const [undoTrash, setUndoTrash] = useState<{ ids: string[]; until: number }>();
  const [discoverRevision, setDiscoverRevision] = useState(0);
  const [confirmRequest, setConfirmRequest] = useState<ConfirmRequest>();

  const refresh = useCallback(async () => {
    try {
      const next = await api.bootstrap();
      setSnapshot(next);
      setError(undefined);
      if (!selectedId && next.accounts[0]) setSelectedId(next.accounts[0].id);
    } catch (reason) {
      setError(String(reason));
    }
  }, [selectedId]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (!isDesktopRuntime) return;
    let unlisten: (() => void) | undefined;
    // Progress carries counters only, so merge it into the run we already hold
    // instead of replacing it. Reload the full run once, on completion.
    void listen<SearchRunProgress>("search-run-progress", (event) => {
      const progress = event.payload;
      setActiveRun((current) =>
        current && current.id !== progress.id ? current : { ...(current as SearchRun), ...progress }
      );
      if (progress.finished) {
        void api
          .getSearchRun(progress.id)
          .then(setActiveRun)
          .catch(() => undefined);
        void refresh();
      }
    }).then((stop) => {
      unlisten = stop;
    });
    return () => unlisten?.();
  }, [refresh]);

  useEffect(() => {
    if (!isDesktopRuntime) return;
    let unlisten: (() => void) | undefined;
    void listen<ResearchJob>("draft-job-progress", (event) => {
      setActiveDraftJob((current) =>
        !current || current.id === event.payload.id ? event.payload : current
      );
      if (event.payload.status === "complete") {
        if (event.payload.accountId === selectedId)
          void api.getProspectPackage(selectedId!, selectedRunId).then(setSelected);
        void refresh();
        setNotice("Prospect package generated and verified locally.");
      } else if (event.payload.status === "failed") {
        setError(event.payload.lastError ?? "Local draft generation failed.");
      }
    }).then((stop) => {
      unlisten = stop;
    });
    return () => unlisten?.();
  }, [refresh, selectedId, selectedRunId]);

  useEffect(() => {
    if (!isDesktopRuntime || activeRun) return;
    const running = snapshot?.searchRuns.find((run) => run.status === "running");
    if (running) {
      void api
        .getSearchRun(running.id)
        .then(setActiveRun)
        .catch((reason) => setError(String(reason)));
    }
  }, [activeRun, snapshot?.searchRuns]);

  useEffect(() => {
    if (!isDesktopRuntime || activeDraftJob || !snapshot?.pendingJobs) return;
    void api
      .listJobs()
      .then((jobs) => {
        const job = jobs.find(
          (item) => item.kind === "generate" && ["pending", "running"].includes(item.status)
        );
        if (job) setActiveDraftJob(job);
      })
      .catch((reason) => setError(String(reason)));
  }, [activeDraftJob, snapshot?.pendingJobs]);

  // Safety net only. The `search-run-progress` event drives the UI; this covers
  // the case where an emit is dropped (every emit is best-effort in the
  // backend). It refetches the whole run, so it must stay infrequent.
  useEffect(() => {
    if (!isDesktopRuntime || activeRun?.status !== "running") return;
    const timer = window.setInterval(() => {
      void api
        .getSearchRun(activeRun.id)
        .then((run) => {
          setActiveRun(run);
          if (run.status !== "running") void refresh();
        })
        .catch((reason) => setError(String(reason)));
    }, 10_000);
    return () => window.clearInterval(timer);
  }, [activeRun?.id, activeRun?.status, refresh]);

  useEffect(() => {
    const timer = window.setInterval(() => void refresh(), 60 * 60 * 1000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    if (!selectedId) {
      setSelected(undefined);
      return;
    }
    void api
      .getProspectPackage(selectedId, selectedRunId)
      .then(setSelected)
      .catch((reason) => setError(String(reason)));
  }, [selectedId, selectedRunId]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: re-run on the job's identity or status, not on every progress update
  useEffect(() => {
    if (!activeDraftJob || !["pending", "running"].includes(activeDraftJob.status)) return;
    const timer = window.setInterval(
      () =>
        void api
          .listJobs()
          .then((jobs) => {
            const latest = jobs.find((job) => job.id === activeDraftJob.id);
            if (latest) setActiveDraftJob(latest);
          })
          .catch((reason) => setError(String(reason))),
      10_000
    );
    return () => window.clearInterval(timer);
  }, [activeDraftJob?.id, activeDraftJob?.status]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: re-run on the job's identity or status, not on every progress update
  useEffect(() => {
    if (
      selectedId &&
      activeDraftJob?.status === "complete" &&
      activeDraftJob.accountId === selectedId
    ) {
      void api.getProspectPackage(selectedId, selectedRunId).then(setSelected).then(refresh);
    }
  }, [
    activeDraftJob?.id,
    activeDraftJob?.status,
    activeDraftJob?.accountId,
    selectedId,
    selectedRunId,
    refresh
  ]);

  useEffect(() => {
    if (!snapshot?.dueForDailyScan) return;
    void api
      .runDailyScan()
      .then(async (count) => {
        if (!count) return;
        let granted = await isPermissionGranted();
        if (!granted) granted = (await requestPermission()) === "granted";
        if (granted) {
          sendNotification({
            title: "Prospecting Workbench",
            body: `${count} account refreshes queued.`
          });
        }
        await refresh();
      })
      .catch((reason) => setError(String(reason)));
  }, [snapshot?.dueForDailyScan, refresh]);

  const withBusy = async (label: string, action: () => Promise<void>) => {
    setBusy(label);
    setError(undefined);
    setNotice(undefined);
    try {
      await action();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(undefined);
    }
  };

  const loadSelected = async () => {
    if (!selectedId) return;
    setSelected(await api.getProspectPackage(selectedId, selectedRunId));
    const accounts = await api.listAccounts();
    setSnapshot((current) => (current ? { ...current, accounts } : current));
  };

  const applyLibrary = async (ids: string[], action: LibraryAction) => {
    const accounts = await api.applyLibraryAction(ids, action);
    setSnapshot((current) => (current ? { ...current, accounts } : current));
    if (activeRun) setActiveRun(await api.getSearchRun(activeRun.id));
    if (selectedId && ids.includes(selectedId))
      setSelected(await api.getProspectPackage(selectedId, selectedRunId));
    if (action === "trash") {
      const until = Date.now() + 8_000;
      setUndoTrash({ ids, until });
      window.setTimeout(
        () => setUndoTrash((current) => (current?.until === until ? undefined : current)),
        8_000
      );
    }
  };

  const requestDraft = async (kind: "initial" | "follow_up") => {
    if (!selectedId) return;
    await withBusy("draft-readiness", async () => {
      const readiness = await api.getDraftReadiness(selectedId);
      if (readiness.blockers.length) throw new Error(readiness.blockers.join(" "));
      if (
        readiness.missingFields.length ||
        readiness.requiresReviewOverride ||
        readiness.requiresPlayApproval
      ) {
        setDraftSetup({ readiness, kind });
        return;
      }
      setActiveDraftJob(
        await api.startDraftGeneration({
          accountId: selectedId,
          provider: "ollama",
          kind,
          overrideReview: false
        })
      );
      setNotice("Local generation queued. You can continue using the app.");
    });
  };

  const saveSetupAndGenerate = async (play: SalesPlay, overrideReview: boolean) => {
    if (!selectedId || !draftSetup) return;
    await withBusy("draft-setup", async () => {
      const saved = await api.saveSalesPlay({ ...play, id: "active", approved: true });
      setSnapshot((current) => (current ? { ...current, salesPlay: saved } : current));
      const request: DraftGenerationRequest = {
        accountId: selectedId,
        provider: "ollama",
        kind: draftSetup.kind,
        overrideReview
      };
      setActiveDraftJob(await api.startDraftGeneration(request));
      setDraftSetup(undefined);
      setNotice("Local generation queued. You can continue using the app.");
    });
  };

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">PW</div>
          <div>
            <strong>Prospecting</strong>
            <span>Workbench</span>
          </div>
        </div>
        <nav aria-label="Primary navigation">
          {(
            [
              ["discover", "Discover", "⌕"],
              ["prospects", "Prospects", "⌁"],
              ["setup", "Setup", "⚙"]
            ] as Array<[View, string, string]>
          ).map(([id, label, icon]) => (
            <button
              type="button"
              className={view === id ? "nav-item active" : "nav-item"}
              onClick={() => setView(id)}
              key={id}
            >
              <span aria-hidden="true">{icon}</span>
              {label}
            </button>
          ))}
        </nav>
        <div className="local-card">
          <span className="status-dot" />
          <div>
            <strong>Local only</strong>
            <span>No cloud. No telemetry.</span>
          </div>
        </div>
      </aside>

      <main>
        <header className="topbar">
          <div>
            <span className="eyebrow">{snapshot?.salesPlay?.name ?? "Local prospecting"}</span>
            <h1>
              {view === "discover"
                ? "Describe what you sell"
                : view === "setup"
                  ? "Offer, compliance, and sources"
                  : "Evidence before outreach"}
            </h1>
          </div>
          <div className="top-actions">
            <Badge tone={snapshot?.salesPlay?.approved ? "success" : "neutral"}>
              {snapshot?.salesPlay?.approved ? "Offer saved" : "Offer profile optional"}
            </Badge>
            <button
              type="button"
              className="button primary"
              onClick={() => {
                if (activeRun?.status !== "running") {
                  setActiveRun(undefined);
                  setNotice(undefined);
                  setError(undefined);
                  setDiscoverRevision((value) => value + 1);
                }
                setView("discover");
              }}
            >
              New search
            </button>
          </div>
        </header>

        {activeRun?.status === "running" && (
          <GlobalSearchProgress
            run={activeRun}
            onOpen={() => setView("discover")}
            onCancel={() =>
              void withBusy("cancel-run", async () =>
                setActiveRun(await api.cancelSearchRun(activeRun.id))
              )
            }
          />
        )}
        {activeDraftJob && ["pending", "running"].includes(activeDraftJob.status) && (
          <GlobalDraftProgress
            job={activeDraftJob}
            onOpen={() => {
              if (activeDraftJob.accountId) setSelectedId(activeDraftJob.accountId);
              setView("prospects");
            }}
          />
        )}

        {error && (
          <div className="alert error">
            <strong>Action blocked</strong>
            <span>{error}</span>
          </div>
        )}
        {notice && (
          <div className="alert success">
            <strong>Status</strong>
            <span>{notice}</span>
          </div>
        )}
        {undoTrash && Date.now() < undoTrash.until && (
          <div className="alert warning">
            <strong>Moved to Trash</strong>
            <span>
              {undoTrash.ids.length} prospect{undoTrash.ids.length === 1 ? "" : "s"} moved.
            </span>
            <button
              type="button"
              className="link-button"
              onClick={() =>
                void withBusy("undo-trash", async () => {
                  await applyLibrary(undoTrash.ids, "restore");
                  setUndoTrash(undefined);
                })
              }
            >
              Undo
            </button>
          </div>
        )}

        {view === "setup" && (
          <>
            <SalesPlayEditor
              initial={snapshot?.salesPlay ?? DEFAULT_PLAY}
              busy={busy === "play"}
              proposing={busy === "propose-play"}
              onPropose={(context, current) =>
                withBusy("propose-play", async () => {
                  const proposed = await api.proposeSalesPlay(context, current);
                  setSnapshot((snapshot) =>
                    snapshot
                      ? { ...snapshot, salesPlay: proposed }
                      : {
                          accounts: [],
                          pendingJobs: 0,
                          dueForDailyScan: false,
                          sourceCapabilities: [],
                          searchRuns: [],
                          salesPlay: proposed
                        }
                  );
                  setNotice("Local proposal ready. Review every field, then approve explicitly.");
                })
              }
              onSave={(play) =>
                withBusy("play", async () => {
                  const saved = await api.saveSalesPlay(play);
                  setSnapshot((current) => (current ? { ...current, salesPlay: saved } : current));
                  setNotice("Sales play saved and approved.");
                  setView("discover");
                })
              }
            />
            <SettingsView
              capabilities={snapshot?.sourceCapabilities ?? []}
              requestConfirm={setConfirmRequest}
              onExport={() =>
                withBusy("export", async () =>
                  setNotice(`Export written to ${await api.exportData()}`)
                )
              }
              onDiagnostics={() =>
                withBusy("diagnostics", async () =>
                  setNotice(`Privacy-safe diagnostics written to ${await api.exportDiagnostics()}`)
                )
              }
              onImport={(payload) =>
                withBusy("import-data", async () => {
                  await api.importData(payload);
                  setSelected(undefined);
                  setSelectedId(undefined);
                  await refresh();
                  setNotice("Local export restored.");
                })
              }
              onClearProspects={() =>
                withBusy("clear-prospects", async () => {
                  await api.clearProspects();
                  setSelected(undefined);
                  setSelectedId(undefined);
                  setActiveRun(undefined);
                  await refresh();
                  setNotice(
                    "All prospects and search history removed. Offer profile and settings kept."
                  );
                })
              }
              onDelete={() =>
                withBusy("delete", async () => {
                  await api.deleteAllData();
                  setSelected(undefined);
                  setSelectedId(undefined);
                  setActiveRun(undefined);
                  await refresh();
                  setNotice("All local prospecting data deleted.");
                })
              }
            />
          </>
        )}

        {view === "discover" && (
          <DiscoverView
            key={discoverRevision}
            capabilities={snapshot?.sourceCapabilities ?? []}
            recentRuns={snapshot?.searchRuns ?? []}
            requestConfirm={setConfirmRequest}
            activeRun={activeRun}
            busy={busy}
            onInterpret={(query, geography, resultLimit, productWebsite) =>
              api.interpretProspectingQuery(query, geography, resultLimit, productWebsite)
            }
            onStart={(brief, reuseFrom) =>
              withBusy("search-run", async () => {
                const run = await api.startSearchRun(brief, reuseFrom);
                setActiveRun(run);
                setNotice(
                  reuseFrom
                    ? "Re-scoring the earlier candidates with your edited signals."
                    : "Discovery started. Evidence-backed candidates will appear progressively."
                );
              })
            }
            onCancel={() =>
              activeRun &&
              withBusy("cancel-run", async () =>
                setActiveRun(await api.cancelSearchRun(activeRun.id))
              )
            }
            onClearRun={() => {
              setActiveRun(undefined);
              setNotice(undefined);
              setError(undefined);
            }}
            onClearHistory={() =>
              withBusy("clear-history", async () => {
                await api.clearSearchHistory();
                setActiveRun(undefined);
                await refresh();
                setNotice("Search history cleared. Saved prospects were kept.");
              })
            }
            onOpenRun={async (runId) => setActiveRun(await api.getSearchRun(runId))}
            onOpenAccount={(accountId, runId) => {
              setSelectedRunId(runId);
              setSelectedId(accountId);
              setView("prospects");
            }}
            onLibraryAction={(ids, action) =>
              withBusy(`library-${action}`, async () => applyLibrary(ids, action))
            }
            onImport={(raw) =>
              withBusy("import", async () => {
                const seeds = parseSeedInput(raw);
                if (!seeds.length) throw new Error("Add at least one domain, URL, or CSV row.");
                const accounts = await api.importAccounts(seeds);
                setSnapshot((current) => (current ? { ...current, accounts } : current));
                setSelectedId(accounts[0]?.id);
                setNotice(`${seeds.length} seed${seeds.length === 1 ? "" : "s"} imported.`);
                setView("prospects");
              })
            }
            onDiscover={(source, query) => api.discoverPublic(source, query)}
            onAddResults={(results) =>
              withBusy("import", async () => {
                const accounts = await api.importAccounts(
                  results.map((result) => ({
                    companyName: result.companyName,
                    domain: result.domain,
                    websiteUrl: result.websiteUrl
                  }))
                );
                setSnapshot((current) => (current ? { ...current, accounts } : current));
                setNotice(
                  `${results.length} public-source result${results.length === 1 ? "" : "s"} added.`
                );
              })
            }
          />
        )}

        {view === "prospects" && (
          <ProspectsView
            accounts={snapshot?.accounts ?? []}
            selected={selected}
            selectedId={selectedId}
            busy={busy}
            draftJob={activeDraftJob}
            onError={setError}
            requestConfirm={setConfirmRequest}
            onSelect={(id) => {
              setSelectedRunId(undefined);
              setSelectedId(id);
            }}
            onLibraryAction={(ids, action) =>
              withBusy(`library-${action}`, async () => applyLibrary(ids, action))
            }
            onPermanentDelete={(ids) =>
              withBusy("permanent-delete", async () => {
                const accounts = await api.permanentlyDeleteAccounts(ids);
                setSnapshot((current) => (current ? { ...current, accounts } : current));
                if (selectedId && ids.includes(selectedId)) {
                  setSelectedId(undefined);
                  setSelected(undefined);
                }
              })
            }
            onResearch={() =>
              withBusy("research", async () => {
                if (!selectedId) return;
                setSelected(await api.researchAccount(selectedId));
                await loadSelected();
                setNotice("Public evidence refreshed.");
              })
            }
            onGenerate={(kind = "initial") => requestDraft(kind)}
            onOutcome={(outcome) =>
              withBusy("outcome", async () => {
                if (!selectedId) return;
                setSelected(await api.setOutcome(selectedId, outcome));
                await loadSelected();
              })
            }
            onSuppress={(suppressed) =>
              withBusy("suppress", async () => {
                if (!selectedId) return;
                setSelected(await api.setSuppression(selectedId, suppressed));
                await loadSelected();
              })
            }
          />
        )}

        {confirmRequest && (
          <ConfirmDialog request={confirmRequest} onDismiss={() => setConfirmRequest(undefined)} />
        )}

        {draftSetup && (
          <DraftSetupDialog
            readiness={draftSetup.readiness}
            busy={busy === "draft-setup"}
            onCancel={() => setDraftSetup(undefined)}
            onSubmit={saveSetupAndGenerate}
          />
        )}
      </main>
    </div>
  );
}

export default App;
