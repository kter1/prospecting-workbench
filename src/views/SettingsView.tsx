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
  onImport: (payload: string, fromPath?: boolean) => void;
  onClearProspects: () => void;
  onDelete: () => void;
  requestConfirm: (request: ConfirmRequest) => void;
}) {
  const [health, setHealth] = useState<OllamaHealth>();
  const [searxngUrl, setSearxngUrl] = useState("");
  const [backupPath, setBackupPath] = useState("");
  const [restoreNotice, setRestoreNotice] = useState("");
  const path = backupPath.trim();
  const valid = /^(?:\/|[A-Za-z]:[\\/]).+\.jsonl$/i.test(path);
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
          Projects stay on this computer. Backups and contact exports can include names, emails,
          phone numbers and notes. Keep these readable files private. Deleting a project leaves
          exports and earlier workspaces in place.
        </p>
        <div className="stack">
          <button type="button" className="button secondary" onClick={onExport}>
            Export local data
          </button>
          <button type="button" className="button secondary" onClick={onDiagnostics}>
            Export privacy-safe diagnostics
          </button>
          <label className="button ghost file-button">
            Restore a JSON export
            <input
              type="file"
              accept="application/json,.json"
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (!file) return;
                event.target.value = "";
                setRestoreNotice("");
                if (file.size > 256 * 1024 * 1024) {
                  setRestoreNotice(
                    "JSON files can be up to 256 MiB. For a streamed JSONL export, use the file path below."
                  );
                  return;
                }
                requestConfirm({
                  title: "Replace this project?",
                  body: `Importing ${file.name} replaces every prospect, evidence row and search in this project. This cannot be undone.`,
                  confirmLabel: "Replace everything",
                  onConfirm: () =>
                    void file
                      .text()
                      .then(onImport)
                      .catch(() => setRestoreNotice("This export could not be read."))
                });
              }}
            />
          </label>
          {restoreNotice && <p role="alert">{restoreNotice}</p>}
          <details className="restore-path">
            <summary>Restore a JSONL backup by path</summary>
            <p>
              For streamed exports, including files over 256 MiB. Restore in a new project to keep
              your existing work.
            </p>
            <label>
              Full path to the local backup
              <input
                placeholder="/Users/me/Backups/project.jsonl"
                value={backupPath}
                onChange={(event) => setBackupPath(event.target.value)}
                spellCheck={false}
              />
            </label>
            {path && !valid && <p>Enter an absolute path ending in .jsonl.</p>}
            <button
              type="button"
              className="button secondary"
              disabled={!valid}
              onClick={() =>
                requestConfirm({
                  title: "Replace this project?",
                  body: `Restoring ${path} replaces the records in this project. Export this project first if you need a copy. This cannot be undone.`,
                  confirmLabel: "Replace everything",
                  onConfirm: () => onImport(path, true)
                })
              }
            >
              Restore from path
            </button>
          </details>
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
                title: "Delete this project’s data?",
                body: "This project’s records and settings will be erased. Other projects, external backups and the original database are kept. Export first if you want a copy. This cannot be undone.",
                confirmLabel: "Delete project data",
                onConfirm: onDelete
              })
            }
          >
            Delete project data
          </button>
        </div>
      </section>
      <section className="panel span-2">
        <h2>Optional local search</h2>
        <p>
          SearXNG receives your search terms. Use your own local instance or a trusted HTTPS server.
          Clear the address to disable it.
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
