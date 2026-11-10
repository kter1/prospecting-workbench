import { searchProgress } from "../lib/search";
import type { ResearchJob, SearchRun } from "../types";

export function GlobalSearchProgress({
  run,
  onOpen,
  onCancel
}: {
  run: SearchRun;
  onOpen: () => void;
  onCancel: () => void;
}) {
  const progress = searchProgress(run);
  return (
    <section className="global-search-progress" aria-label="Active search progress">
      <button type="button" onClick={onOpen} className="global-search-copy">
        <span className="status-dot" />
        <span>
          <strong>{run.progressStage}</strong>
          <small>
            {run.progressTotal
              ? `${run.progressCompleted} of ${run.progressTotal} candidates checked`
              : "Public-source discovery"}
          </small>
        </span>
      </button>
      <div className="global-progress-meter">
        <div
          className="progress-track"
          role="progressbar"
          aria-label={run.progressStage}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={progress}
        >
          <span style={{ width: `${progress}%` }} />
        </div>
      </div>
      <strong className="global-progress-percent">{progress}%</strong>
      <button type="button" className="button ghost" onClick={onCancel}>
        Cancel
      </button>
    </section>
  );
}

export function GlobalDraftProgress({ job, onOpen }: { job: ResearchJob; onOpen: () => void }) {
  return (
    <section className="global-search-progress draft-progress" aria-label="Local draft progress">
      <button type="button" onClick={onOpen} className="global-search-copy">
        <span className="status-dot" />
        <span>
          <strong>{job.progressStage}</strong>
          <small>Local Ollama drafting · {job.status}</small>
        </span>
      </button>
      <div className="global-progress-meter">
        <div
          className="progress-track"
          role="progressbar"
          aria-label={job.progressStage}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={job.progressPercent}
        >
          <span style={{ width: `${job.progressPercent}%` }} />
        </div>
      </div>
      <strong className="global-progress-percent">{job.progressPercent}%</strong>
    </section>
  );
}
