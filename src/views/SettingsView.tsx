import { useEffect, useState } from "react";
import { api } from "../api";
import { Badge } from "../components/Badge";
import type { ConfirmRequest } from "../components/ConfirmDialog";
import type { DashboardSnapshot, OllamaHealth } from "../types";

export function SettingsView({
  capabilities,
  onExport,
  onDiagnostics,
  onImport,
  onClearProspects,
  onDelete,
  requestConfirm
}: {
  capabilities: DashboardSnapshot["sourceCapabilities"];
  onExport: () => void;
  onDiagnostics: () => void;
  onImport: (payload: string) => void;
  onClearProspects: () => void;
  onDelete: () => void;
  requestConfirm: (request: ConfirmRequest) => void;
}) {
  const [health, setHealth] = useState<OllamaHealth>();
  const [searxngUrl, setSearxngUrl] = useState("");
  const [sourceNotice, setSourceNotice] = useState("");
  useEffect(() => {
    void api
      .ollamaHealth()
      .then(setHealth)
      .catch(() =>
        setHealth({
          reachable: false,
          modelInstalled: false,
          modelTag: "qwen3.5:9b",
          message: "Ollama is not reachable."
        })
      );
  }, []);
  useEffect(() => {
    void api.getSearxngUrl().then(setSearxngUrl);
  }, []);
  return (
    <div className="page-grid">
      <section className="panel">
        <h2>Local model</h2>
        <div className="health-card">
          <span className={health?.modelInstalled ? "health-icon ok" : "health-icon"}>◎</span>
          <div>
            <strong>{health?.modelTag ?? "Checking…"}</strong>
            <p>{health?.message}</p>
          </div>
        </div>
        <p className="muted">
          Requires 16 GB RAM and about 12 GB of free disk. The workbench never falls back to hosted
          models.
        </p>
      </section>
      <section className="panel">
        <h2>Data controls</h2>
        <p>
          All prospecting data lives in the local application directory. Raw HTML is discarded after
          evidence extraction.
        </p>
        <div className="stack">
          <button type="button" className="button secondary" onClick={onExport}>
            Export local data
          </button>
          <button type="button" className="button secondary" onClick={onDiagnostics}>
            Export privacy-safe diagnostics
          </button>
          <label className="button ghost file-button">
            Restore local export
            <input
              type="file"
              accept="application/json,.json"
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (!file) return;
                if (file.size > 25 * 1024 * 1024) {
                  setSourceNotice("Import exceeds the 25 MB limit.");
                  return;
                }
                requestConfirm({
                  title: "Replace all local data?",
                  body: `Importing ${file.name} replaces every prospect, evidence row and search in this app. This cannot be undone.`,
                  confirmLabel: "Replace everything",
                  onConfirm: () => void file.text().then(onImport)
                });
                event.target.value = "";
              }}
            />
          </label>
          <button
            type="button"
            className="button ghost danger-text"
            onClick={() =>
              requestConfirm({
                title: "Clear all prospects?",
                body: "Every prospect, its evidence, contacts and drafts will be removed, along with all search history. Your offer profile, sender identity and settings are kept.",
                confirmLabel: "Clear prospects",
                onConfirm: onClearProspects
              })
            }
          >
            Clear all prospects
          </button>
          <button
            type="button"
            className="button ghost danger-text"
            onClick={() =>
              requestConfirm({
                title: "Delete everything?",
                body: "All prospects, evidence, searches, drafts, your offer profile and every setting will be erased. Export first if you want a copy. This cannot be undone.",
                confirmLabel: "Delete all data",
                onConfirm: onDelete
              })
            }
          >
            Delete all data
          </button>
        </div>
      </section>
      <section className="panel span-2">
        <h2>Optional local search</h2>
        <p>
          SearXNG is never required. Add a base URL only if you operate your own instance; clearing
          it disables the adapter.
        </p>
        <div className="inline-form">
          <input
            aria-label="SearXNG base URL"
            value={searxngUrl}
            onChange={(event) => setSearxngUrl(event.target.value)}
            placeholder="http://127.0.0.1:8080"
          />
          <button
            type="button"
            className="button secondary"
            onClick={() =>
              void api.setSearxngUrl(searxngUrl).then((saved) => {
                setSearxngUrl(saved);
                setSourceNotice(saved ? "SearXNG configured." : "SearXNG disabled.");
              })
            }
          >
            Save source
          </button>
        </div>
        {sourceNotice && <p className="muted">{sourceNotice}</p>}
      </section>
      <section className="panel span-2">
        <h2>Source capabilities</h2>
        <div className="source-grid">
          {capabilities.map((item) => (
            <div key={item.id}>
              <Badge tone={item.enabled ? "success" : "neutral"}>
                {item.enabled ? "Ready" : "Optional"}
              </Badge>
              <strong>{item.name}</strong>
              <p>{item.detail}</p>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
