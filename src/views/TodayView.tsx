import { useEffect, useState } from "react";
import {
  type Inbox,
  nativeWorkspace,
  type ProjectInfo,
  projectId,
  switchProject,
  workspace
} from "../workspace";
import "./today.css";

export function ProjectPicker({ onError }: { onError: (message: string) => void }) {
  const [items, setItems] = useState<ProjectInfo[]>([]);
  const [editing, setEditing] = useState<"new" | "rename">();
  const [name, setName] = useState("");
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    if (!nativeWorkspace) return;
    void workspace
      .list()
      .then((projects) => {
        if (!projects.some((item) => item.id === projectId) && projectId !== "default")
          switchProject("default");
        else setItems(projects);
      })
      .catch((e) => onError(String(e)));
  }, [onError]);
  if (!nativeWorkspace) return null;
  return (
    <div className="project-picker">
      <label htmlFor="active-project">Project</label>
      {editing ? (
        <form
          onSubmit={async (event) => {
            event.preventDefault();
            if (!name.trim() || saving) return;
            setSaving(true);
            try {
              const saved = await workspace.save(
                name.trim(),
                editing === "rename" ? projectId : undefined
              );
              if (saved.id !== projectId) switchProject(saved.id);
              else {
                setItems((items) => items.map((p) => (p.id === saved.id ? saved : p)));
                setEditing(undefined);
              }
            } catch (e) {
              onError(String(e));
            } finally {
              setSaving(false);
            }
          }}
        >
          <input
            id="active-project"
            value={name}
            placeholder="Project name"
            required
            maxLength={80}
            onChange={(e) => setName(e.target.value)}
          />
          <div>
            <button type="submit" disabled={saving || !name.trim()}>
              Save
            </button>
            <button type="button" onClick={() => setEditing(undefined)}>
              Cancel
            </button>
          </div>
        </form>
      ) : (
        <>
          <select
            id="active-project"
            value={projectId}
            onChange={(e) => switchProject(e.target.value)}
          >
            {items.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <div>
            <button
              type="button"
              onClick={() => {
                setName("");
                setEditing("new");
              }}
            >
              + New project
            </button>
            <button
              type="button"
              onClick={() => {
                setName(items.find((p) => p.id === projectId)?.name ?? "");
                setEditing("rename");
              }}
            >
              Rename
            </button>
          </div>
        </>
      )}
    </div>
  );
}

function when(at: string) {
  if (at.length === 10) return new Date(`${at}T12:00:00`).toLocaleDateString();
  return new Date(at).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit"
  });
}

export function TodayView({
  data,
  onOpen,
  onSearch,
  onRead,
  onDiscover
}: {
  data: Inbox;
  onOpen: (account: string, run?: string) => void;
  onSearch: (run: string) => void;
  onRead: (id: string) => void;
  onDiscover: () => void;
}) {
  return (
    <div className="today">
      <div className="today-tasks">
        {(["due", "activity"] as const).map((group) => (
          <section key={group} className="today-pane">
            <h2>
              {group === "due" ? "Follow-ups due" : "Since your last review"}{" "}
              <span>{data[group].length}</span>
            </h2>
            {data[group].length === 0 ? (
              <p>
                {group === "due"
                  ? "After you record contact, choose a follow-up date on the prospect."
                  : "New matches and changes to eligibility will appear here."}
              </p>
            ) : (
              data[group].map((entry) => (
                <article key={entry.id}>
                  <div>
                    <button
                      type="button"
                      className="link-button"
                      onClick={() => onOpen(entry.accountId, entry.runId)}
                    >
                      {entry.name}
                    </button>
                    <p>
                      {entry.detail} · {when(entry.at)}
                    </p>
                  </div>
                  {group === "activity" && (
                    <button type="button" className="button ghost" onClick={() => onRead(entry.id)}>
                      Dismiss
                    </button>
                  )}
                </article>
              ))
            )}
          </section>
        ))}
      </div>
      <section className="today-pane">
        <h2>
          Saved searches <span>{data.schedules.length}</span>
        </h2>
        <p>
          Discovery finds new companies. Watchlist checks revisit existing evidence. Both pause when
          you close the app.
        </p>
        {!data.schedules.length && (
          <button type="button" className="button primary" onClick={onDiscover}>
            Start a search
          </button>
        )}
        {data.schedules.map((item) => (
          <article key={item.briefId}>
            <div>
              <button type="button" className="link-button" onClick={() => onSearch(item.runId)}>
                {item.query}
              </button>
              <p>
                Discovery {item.nextRunAt ? when(item.nextRunAt) : "on request"} · Watchlist{" "}
                {item.watchEnabled
                  ? item.nextCheckAt
                    ? when(item.nextCheckAt)
                    : "idle"
                  : "paused"}
              </p>
              {item.watchEnabled && item.dueChecks != null && (
                <small>
                  {item.dueChecks} due · {item.retrying ?? 0} waiting to retry ·{" "}
                  {item.exhausted ?? 0} need a new source or manual check
                </small>
              )}
            </div>
          </article>
        ))}
      </section>
    </div>
  );
}
