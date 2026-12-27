import { useEffect, useRef, useState } from "react";
import { splitList } from "../lib/format";
import type { SalesPlay } from "../types";

export function SalesPlayEditor({
  initial,
  busy,
  proposing,
  onPropose,
  onSave
}: {
  initial: SalesPlay;
  busy: boolean;
  proposing: boolean;
  onPropose: (context: string, current: SalesPlay) => void;
  onSave: (play: SalesPlay) => void;
}) {
  const [play, setPlay] = useState(initial);
  const [proposalContext, setProposalContext] = useState("");
  const previous = useRef(initial);
  useEffect(() => {
    // The dashboard polls once a minute. A fresh copy of the same saved play
    // should leave an in-progress edit untouched.
    if (JSON.stringify(previous.current) === JSON.stringify(initial)) return;
    // A proposal is temporary. Retain the saved baseline so the next poll
    // cannot replace the proposal with that same saved version.
    if (initial.approved) previous.current = initial;
    setPlay(initial);
  }, [initial]);
  const update = <K extends keyof SalesPlay>(key: K, value: SalesPlay[K]) =>
    setPlay((current) => ({ ...current, [key]: value }));

  return (
    <form
      className="page-grid play-grid"
      onSubmit={(event) => {
        event.preventDefault();
        onSave({ ...play, approved: true });
      }}
    >
      <section className="panel span-2 proposal-panel">
        <div>
          <span className="step">Local setup</span>
          <h2>Start from a website or description</h2>
          <p>
            Ollama can propose the play structure. Website text is sanitized and treated as
            untrusted evidence. The proposal remains unapproved until you review it.
          </p>
        </div>
        <div>
          <textarea
            value={proposalContext}
            onChange={(event) => setProposalContext(event.target.value)}
            placeholder="https://your-company.example, or describe the offer, customers, and proof you can substantiate."
          />
          <button
            type="button"
            className="button secondary wide"
            disabled={proposing}
            onClick={() => onPropose(proposalContext, play)}
          >
            {proposing ? "Proposing locally…" : "Propose with Ollama"}
          </button>
        </div>
      </section>
      <section className="panel span-2">
        <div className="section-heading">
          <div>
            <span className="step">01</span>
            <h2>Offer and audience</h2>
          </div>
          <p>
            These stable offer details inform future query interpretation. Every search brief is
            still reviewed separately.
          </p>
        </div>
        <div className="form-grid">
          <label>
            Play name
            <input value={play.name} onChange={(e) => update("name", e.target.value)} required />
          </label>
          <label className="span-2">
            What are you offering?
            <textarea
              value={play.offer}
              onChange={(e) => update("offer", e.target.value)}
              required
              placeholder="Describe the result you create and for whom."
            />
          </label>
          <label>
            ICP industries
            <input
              value={play.icpIndustries.join(", ")}
              onChange={(e) => update("icpIndustries", splitList(e.target.value))}
              placeholder="Healthcare, logistics"
            />
          </label>
          <label>
            Company sizes
            <input
              value={play.companySizes.join(", ")}
              onChange={(e) => update("companySizes", splitList(e.target.value))}
              placeholder="11–50, 51–200"
            />
          </label>
          <label>
            Target personas
            <input
              value={play.targetPersonas.join(", ")}
              onChange={(e) => update("targetPersonas", splitList(e.target.value))}
              placeholder="Founder, VP Operations"
            />
          </label>
          <label>
            Exclusions
            <input
              value={play.exclusions.join(", ")}
              onChange={(e) => update("exclusions", splitList(e.target.value))}
              placeholder="Agencies, non-US"
            />
          </label>
          <label className="span-2">
            Proof points
            <textarea
              value={play.proofPoints.join("\n")}
              onChange={(e) => update("proofPoints", splitList(e.target.value))}
              placeholder="One factual proof point per line"
            />
          </label>
        </div>
      </section>
      <section className="panel">
        <div className="section-heading">
          <div>
            <span className="step">02</span>
            <h2>Voice</h2>
          </div>
        </div>
        <label>
          Tone
          <input value={play.tone} onChange={(e) => update("tone", e.target.value)} required />
        </label>
        <label>
          Call to action
          <textarea value={play.cta} onChange={(e) => update("cta", e.target.value)} required />
        </label>
      </section>
      <section className="panel">
        <div className="section-heading">
          <div>
            <span className="step">03</span>
            <h2>Commercial identity</h2>
          </div>
        </div>
        <p className="muted">
          These fields are optional for research but required before a commercial draft can be
          generated.
        </p>
        <label>
          Sender name
          <input value={play.senderName} onChange={(e) => update("senderName", e.target.value)} />
        </label>
        <label>
          Company
          <input
            value={play.senderCompany}
            onChange={(e) => update("senderCompany", e.target.value)}
          />
        </label>
        <label>
          Postal address
          <textarea
            value={play.postalAddress}
            onChange={(e) => update("postalAddress", e.target.value)}
          />
        </label>
        <label>
          Opt-out wording
          <textarea
            value={play.optOutText}
            onChange={(e) => update("optOutText", e.target.value)}
          />
        </label>
        <button type="submit" className="button primary wide" disabled={busy}>
          {busy ? "Saving…" : "Approve offer profile"}
        </button>
      </section>
    </form>
  );
}
