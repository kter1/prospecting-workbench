import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useEffectEvent, useRef, useState } from "react";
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
import type { DiscoveryPosition } from "./views/DiscoveryResults";
import { ProspectsView } from "./views/ProspectsView";
import { SalesPlayEditor } from "./views/SalesPlayEditor";
import { SettingsView } from "./views/SettingsView";
import { ProjectPicker, TodayView } from "./views/TodayView";
import { type Inbox, nativeWorkspace, projectId, workspace } from "./workspace";

type View = "today" | "discover" | "prospects" | "setup";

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
  const lastProgress = useRef({ id: "", at: 0 });
  const [selectedRunId, setSelectedRunId] = useState<string>();
  const [position, setPosition] = useState<DiscoveryPosition>();
  const [activeDraftJob, setActiveDraftJob] = useState<ResearchJob>();
  const [draftSetup, setDraftSetup] = useState<{
    readiness: DraftReadiness;
    accountId: string;
    searchRunId?: string;
    kind: "initial" | "follow_up";
  }>();
  const [undoTrash, setUndoTrash] = useState<{ ids: string[]; until: number }>();
  const [discoverRevision, setDiscoverRevision] = useState(0);
  const [confirmRequest, setConfirmRequest] = useState<ConfirmRequest>();

  const [inbox, setInbox] = useState<Inbox>({ activity: [], due: [], schedules: [], passes: [] });
  const firstVisit = useRef(true);
  const selection = useRef("");
  const requestNumber = useRef(0);
  const selectionKey = JSON.stringify([selectedId, selectedRunId]);
  selection.current = selectionKey;
  const loadPackage = useCallback(async () => {
    if (!selectedId || selection.current !== selectionKey) return;
    const number = ++requestNumber.current;
    try {
      const pkg = await api.getProspectPackage(selectedId, selectedRunId);
      if (
        selection.current === selectionKey &&
        number === requestNumber.current &&
        pkg.account.id === selectedId
      )
        setSelected(pkg);
    } catch (e) {
      if (selection.current === selectionKey && number === requestNumber.current)
        setError(String(e));
    }
  }, [selectedId, selectedRunId, selectionKey]);
  const refreshInbox = useCallback(async () => {
    if (!nativeWorkspace) return;
    const data = await workspace.inbox();
    setInbox(data);
    if (firstVisit.current && (data.schedules.length || data.due.length || data.activity.length))
      setView("today");
    firstVisit.current = false;
  }, []);
  const refresh = useCallback(async () => {
    try {
      const next = await api.bootstrap();
      setSnapshot(next);
      setError(undefined);
      setSelectedId((current) => current ?? next.accounts[0]?.id);
      await refreshInbox();
    } catch (reason) {
      setError(String(reason));
    }
  }, [refreshInbox]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (!isDesktopRuntime) return;
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen<SearchRunProgress>(`search-run-progress:${projectId}`, ({ payload }) => {
      lastProgress.current = { id: payload.id, at: Date.now() };
      setActiveRun((current) => {
        if (!current || current.id !== payload.id || current.status !== "running") return current;
        if (current.page || payload.candidateCount > 60) {
          // Paged lists are read directly from SQLite. Never append individual
          // progress records to a partial results page.
          const { changed: _changed, ...counts } = payload;
          return { ...current, ...counts };
        }
        const changed = new Map(payload.changed?.map((row) => [row.account.id, row]));
        const accounts = current.accounts.map((row) => {
          const next = changed.get(row.account.id);
          changed.delete(row.account.id);
          return next ?? row;
        });
        accounts.push(...changed.values());
        accounts.sort((a, b) => (a.rank ?? Infinity) - (b.rank ?? Infinity));
        return { ...current, ...payload, accounts };
      });
      if (payload.finished) {
        void api
          .getSearchRun(payload.id)
          .then((run) => setActiveRun((current) => (current?.id === run.id ? run : current)))
          .catch((e) => setError(String(e)));
        void refresh();
      }
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [refresh]);

  useEffect(() => {
    if (!isDesktopRuntime) return;
    let unlisten: (() => void) | undefined;
    void listen<ResearchJob>(`draft-job-progress:${projectId}`, (event) => {
      setActiveDraftJob((current) =>
        !current || current.id === event.payload.id ? event.payload : current
      );
      if (event.payload.status === "complete") {
        void refresh();
        setNotice("Prospect package generated and verified locally.");
      } else if (event.payload.status === "failed") {
        setError(event.payload.lastError ?? "Local draft generation failed.");
      }
    }).then((stop) => {
      unlisten = stop;
    });
    return () => unlisten?.();
  }, [refresh]);

  useEffect(() => {
    if (!isDesktopRuntime || activeRun) return;
    const running = snapshot?.searchRuns.find((run) => run.status === "running");
    if (running) {
      void api
        .getSearchRun(running.id)
        .then((run) => setActiveRun((current) => current ?? run))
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

  // Read an overview only after a gap in best-effort progress events.
  // Never queue multiple overview reads behind a slow source import.
  useEffect(() => {
    if (!isDesktopRuntime || activeRun?.status !== "running") return;
    let pending = false;
    const timer = window.setInterval(() => {
      const { id, at } = lastProgress.current;
      if (pending || (id === activeRun.id && Date.now() - at < 10_000)) return;
      pending = true;
      void api
        .getSearchRun(activeRun.id)
        .then((run) => {
          setActiveRun((current) =>
            current?.id === run.id &&
            current.status === "running" &&
            (run.status !== "running" || current.researchedCount <= run.researchedCount)
              ? run
              : current
          );
          if (run.status !== "running") void refresh();
        })
        .catch((reason) => setError(String(reason)))
        .finally(() => {
          pending = false;
        });
    }, 10_000);
    return () => window.clearInterval(timer);
  }, [activeRun?.id, activeRun?.status, refresh]);

  useEffect(() => {
    setSelected(undefined);
    setDraftSetup(undefined);
    void loadPackage();
  }, [loadPackage]);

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
      void loadPackage().then(refresh);
    }
  }, [
    activeDraftJob?.id,
    activeDraftJob?.status,
    activeDraftJob?.accountId,
    selectedId,
    loadPackage,
    refresh
  ]);

  // Watch checks can change an already completed search and an open prospect.
  // Use the current selection when work finishes without restarting the scheduler.
  const refreshAfterChecks = useEffectEvent(async () => {
    await refresh();
    if (view === "prospects" && selectedId) await loadPackage();
    if (activeRun && activeRun.status !== "running") {
      const updated = await api.getSearchRun(activeRun.id);
      setActiveRun((current) =>
        current?.id === updated.id && current.status !== "running" ? updated : current
      );
    }
  });

  useEffect(() => {
    if (!nativeWorkspace) return;
    let stopped = false;
    let running = false;
    async function tick() {
      if (stopped || running) return;
      running = true;
      try {
        await workspace.runDue();
        if (!stopped) await refreshAfterChecks();
      } catch (e) {
        if (!stopped) setError(String(e));
      } finally {
        running = false;
      }
    }
    const start = window.setTimeout(tick, 750);
    const timer = window.setInterval(tick, 60_000);
    return () => {
      stopped = true;
      window.clearTimeout(start);
      window.clearInterval(timer);
    };
  }, []);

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
    await loadPackage();
    await refreshInbox();
    const accounts = await api.listAccounts();
    setSnapshot((current) => (current ? { ...current, accounts } : current));
  };

  const applyLibrary = async (ids: string[], action: LibraryAction) => {
    const accounts = await api.applyLibraryAction(ids, action);
    setSnapshot((current) => (current ? { ...current, accounts } : current));
    if (activeRun) setActiveRun(await api.getSearchRun(activeRun.id));
    if (selectedId && ids.includes(selectedId)) await loadPackage();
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
    if (!selectedId || selected?.account.id !== selectedId) return;
    const searchRunId = selectedRunId ?? selected.discoveryContext?.searchRunId;
    await withBusy("draft-readiness", async () => {
      const readiness = await api.getDraftReadiness(selectedId, searchRunId);
      if (selection.current !== selectionKey) return;
      if (readiness.blockers.length) throw new Error(readiness.blockers.join(" "));
      if (
        readiness.missingFields.length ||
        readiness.requiresReviewOverride ||
        readiness.requiresPlayApproval
      ) {
        setDraftSetup({ readiness, kind, accountId: selectedId, searchRunId });
        return;
      }
      setActiveDraftJob(
        await api.startDraftGeneration({
          accountId: selectedId,
          searchRunId,
          provider: "ollama",
          kind,
          overrideReview: false
        })
      );
      setNotice("Local generation queued. You can continue using the app.");
    });
  };

  const saveSetupAndGenerate = async (play: SalesPlay, overrideReview: boolean) => {
    if (!selectedId || !draftSetup || draftSetup.accountId !== selectedId) return;
    await withBusy("draft-setup", async () => {
      const saved = await api.saveSalesPlay({ ...play, id: "active", approved: true });
      setSnapshot((current) => (current ? { ...current, salesPlay: saved } : current));
      if (selection.current !== selectionKey) return;
      const request: DraftGenerationRequest = {
        accountId: draftSetup.accountId,
        searchRunId: draftSetup.searchRunId,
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
        <ProjectPicker onError={setError} />
        <nav aria-label="Primary navigation">
          {(
            [
              ["today", "Today", "◷"],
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
              {view === "today"
                ? "Today"
                : view === "discover"
                  ? activeRun
                    ? "Search results"
                    : "Discover"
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

        {view !== "discover" && activeRun?.status === "running" && (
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
              if (activeDraftJob.accountId) {
                setSelectedRunId(activeDraftJob.request?.searchRunId);
                setSelectedId(activeDraftJob.accountId);
              }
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

        {view === "today" && (
          <TodayView
            data={inbox}
            onOpen={(id, run) => {
              setSelectedRunId(run);
              setSelectedId(id);
              setView("prospects");
            }}
            onRead={(id) =>
              void withBusy("read", async () => {
                await workspace.read(id);
                await refreshInbox();
              })
            }
            onDiscover={() => setView("discover")}
            onSearch={(id) =>
              void withBusy("open", async () => {
                setActiveRun(await api.getSearchRun(id));
                setView("discover");
              })
            }
          />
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
              onImport={(payload, fromPath) =>
                withBusy("import-data", async () => {
                  if (fromPath) await api.restoreBackupPath(payload);
                  else await api.importData(payload);
                  setSelected(undefined);
                  setSelectedId(undefined);
                  setSelectedRunId(undefined);
                  setActiveRun(undefined);
                  await refresh();
                  setNotice(
                    "Project restored. Scheduling and watchlist checks are paused until you enable them."
                  );
                })
              }
              onClearProspects={() =>
                withBusy("clear-prospects", async () => {
                  await api.clearProspects();
                  setSelected(undefined);
                  setSelectedId(undefined);
                  setSelectedRunId(undefined);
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
                  setSelectedRunId(undefined);
                  setActiveRun(undefined);
                  await refresh();
                  setNotice(
                    "Project data deleted. External backups and the original database are unchanged."
                  );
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
            returnToId={activeRun && selectedRunId === activeRun.id ? selectedId : undefined}
            position={position}
            onRemember={setPosition}
            passes={inbox.passes}
            schedule={inbox.schedules.find((s) => s.briefId === activeRun?.briefId)}
            onSchedule={
              nativeWorkspace && activeRun
                ? (hours, watch) =>
                    withBusy("schedule", async () => {
                      await workspace.schedule(activeRun.briefId, hours, watch);
                      await refreshInbox();
                    })
                : undefined
            }
            onPause={
              nativeWorkspace && activeRun
                ? () =>
                    withBusy("pause", async () => setActiveRun(await api.pauseSearch(activeRun.id)))
                : undefined
            }
            onResume={
              nativeWorkspace && activeRun
                ? () =>
                    withBusy("resume", async () =>
                      setActiveRun(await workspace.resume(activeRun.id))
                    )
                : undefined
            }
            onImportForSearch={
              nativeWorkspace
                ? (raw, brief) =>
                    withBusy("import", async () => {
                      setActiveRun(await workspace.import(brief, parseSeedInput(raw)));
                      await refresh();
                    })
                : undefined
            }
            busy={busy}
            onInterpret={(query, geography, resultLimit, productWebsite) =>
              api.interpretProspectingQuery(query, geography, resultLimit, productWebsite)
            }
            onStart={(brief, reuseFrom) =>
              withBusy("search-run", async () => {
                const run = await api.startSearchRun(brief, reuseFrom);
                setActiveRun(run);
                setNotice(undefined);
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
                setSelectedRunId(undefined);
                if (!selectedRunId) await loadPackage();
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
                setSelectedRunId(undefined);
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
            selected={
              selected?.account.id === selectedId &&
              (!selectedRunId || selected?.discoveryContext?.searchRunId === selectedRunId)
                ? selected
                : undefined
            }
            runId={selectedRunId}
            play={snapshot?.salesPlay}
            onRefresh={async () => {
              await loadSelected();
              if (activeRun) {
                const updated = await api.getSearchRun(activeRun.id);
                setActiveRun((current) => (current?.id === updated.id ? updated : current));
              }
            }}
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
                  setSelectedRunId(undefined);
                  setSelected(undefined);
                }
              })
            }
            onResearch={() =>
              withBusy("research", async () => {
                if (!selectedId) return;
                await api.researchAccount(selectedId);
                await loadSelected();
                setNotice("Public evidence refreshed.");
              })
            }
            onGenerate={(kind = "initial") => requestDraft(kind)}
            onOutcome={(outcome) =>
              withBusy("outcome", async () => {
                if (!selectedId) return;
                await api.setOutcome(selectedId, outcome);
                await loadSelected();
              })
            }
            onSuppress={(suppressed) =>
              withBusy("suppress", async () => {
                if (!selectedId) return;
                await api.setSuppression(selectedId, suppressed);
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
