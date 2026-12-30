import { useEffect, useRef, useState } from "react";
import { isDesktopRuntime } from "../api";
import { openExternal } from "../lib/external";
import { safePublicWebsite } from "../lib/search";
import type { Evidence, ProspectPackage, SalesPlay } from "../types";
import { type Detail, workspace } from "../workspace";
import { isCurrent, needsCitation, Quotes } from "./EvidenceSources";

type Channel = "Email" | "Form" | "Call";
interface Route {
  channel: Channel;
  label: string;
  cited: string[];
  url?: string;
}

// Public business data is actionable only when the source agrees with this
// company. Route eligibility is checked again on desktop at the moment of copy.
function routesFor(
  selected: ProspectPackage,
  evidence: Map<string, Evidence>,
  tv: boolean,
  detail?: Detail
) {
  const byChannel = new Map<Channel, Route>();
  const domain = selected.account.domain?.toLowerCase();
  const official = (row: Evidence) => {
    const url = safePublicWebsite(row.sourceUrl);
    if (!url || !domain) return false;
    const host = new URL(url).hostname;
    return host === domain || host.endsWith(`.${domain}`);
  };
  if (tv) {
    const matched = selected.discoveryContext?.matchedFeatures ?? [];
    const required = ["tv_queries", "tv_format", "tv_route"].map((id) =>
      matched.find((f) => f.ruleId === id)
    );
    const route = required[2];
    const row = route && evidence.get(route.evidenceIds[0]);
    if (
      !route ||
      !row ||
      required.some(
        (f) =>
          !f?.evidenceIds.length ||
          !f.evidenceIds.every((id) => {
            const source = evidence.get(id);
            return (
              source &&
              official(source) &&
              isCurrent(source) &&
              Date.parse(source.retrievedAt) >= Date.now() - 7 * 86400000
            );
          })
      )
    )
      return [];
    const form = row.sourceKind === "tv_form";
    return [
      {
        channel: form ? "Form" : "Email",
        label: route.label,
        cited: [...new Set(required.flatMap((f) => f?.evidenceIds ?? []))],
        url: form ? safePublicWebsite(row.sourceUrl) : undefined
      }
    ] satisfies Route[];
  }
  if (detail?.usableContacts) {
    const usable = detail.usableContacts;
    const primary = selected.contacts.find((c) => c.id === detail.primaryContactId)?.value;
    return selected.contacts
      .flatMap((contact): Route[] => {
        const ids = usable[contact.id];
        if (
          contact.accountId !== selected.account.id ||
          !ids?.length ||
          (!domain && (new Set(ids).size < 2 || contact.kind !== "company_main")) ||
          !ids.every((id) => {
            const source = evidence.get(id);
            return (
              source &&
              isCurrent(source) &&
              Date.parse(source.retrievedAt) >= Date.now() - 30 * 86400000
            );
          })
        )
          return [];
        return [
          {
            channel: contact.kind.endsWith("email") ? "Email" : "Call",
            label: contact.value,
            cited: ids
          }
        ];
      })
      .sort((a, b) => Number(b.label === primary) - Number(a.label === primary));
  }
  for (const contact of selected.contacts) {
    const source = evidence.get(contact.evidenceId);
    if (
      contact.accountId !== selected.account.id ||
      !source ||
      !isCurrent(source) ||
      source.sourceKind === "user_import" ||
      source.sourceKind === "openstreetmap_record" ||
      !official(source)
    )
      continue;
    const channel = contact.kind.endsWith("email") ? "Email" : "Call";
    if (!byChannel.has(channel) || contact.kind === "role_email" || contact.kind === "company_main")
      byChannel.set(channel, { channel, label: contact.value, cited: [source.id] });
  }
  return Array.from(byChannel.values()).sort(
    (a, b) => Number(a.channel === "Call") - Number(b.channel === "Call")
  );
}

export function outreachState(selected: ProspectPackage, detail?: Detail) {
  const context = selected.discoveryContext;
  const tv = Boolean(
    detail?.tv || context?.matchedFeatures.some((feature) => feature.ruleId.startsWith("tv_"))
  );
  const evidence = new Map(
    selected.evidence
      .filter((row) => row.accountId === selected.account.id)
      .map((row) => [row.id, row])
  );
  const routes = routesFor(selected, evidence, tv, detail);
  const blocked = !detail
    ? "Checking outreach eligibility…"
    : selected.account.trashedAt || selected.suppressed || detail.blockedElsewhere
      ? "This company is on hold. Outreach is blocked."
      : detail.routeBlocker ||
        (detail.notes.decision === "pass"
          ? "Reopen this passed prospect before outreach."
          : context &&
              (context.state !== "qualified" ||
                context.resultTier === "excluded" ||
                context.assessment?.hardGates.some((gate) => gate.status !== "pass") ||
                context.matchedFeatures.some(
                  (feature) =>
                    needsCitation(feature) &&
                    (!feature.evidenceIds.length ||
                      feature.evidenceIds.some((id) => !isCurrent(evidence.get(id))))
                ))
            ? "Resolve the qualification gaps before outreach."
            : !routes.length
              ? tv
                ? "Recheck the invitation, TV eligibility and official query channel."
                : "Check for a current, published business email or phone."
              : undefined);
  const draft = selected.draft;
  const current = (ids: string[]) =>
    ids.length > 0 && ids.every((id) => isCurrent(evidence.get(id)));
  const canFollowUp = Boolean(
    detail?.contacted && ["contacted", "replied", "meeting"].includes(selected.latestOutcome ?? "")
  );
  const staleDraft =
    detail?.draftBlocker ||
    (draft?.kind === "follow_up" && !canFollowUp
      ? "The latest outcome no longer supports this follow-up."
      : undefined) ||
    (draft &&
    (!draft.verified ||
      !draft.claimEvidence.length ||
      !draft.claimEvidence.every((item) => current(item.evidenceIds)))
      ? "The previous draft has unsupported claims. Generate a new one."
      : undefined);
  const usableDraft = Boolean(draft && !blocked && !staleDraft);
  return {
    evidence,
    tv,
    routes,
    blocked,
    staleDraft,
    canFollowUp,
    usableDraft,
    usableCall: usableDraft && !tv && selected.callBrief && current(selected.callBrief.evidenceIds)
  };
}

function starter(channel: Channel, tv: boolean, play?: SalesPlay) {
  if (tv)
    return {
      subject: "Television project query",
      body: "Hello,\n\nI’m writing in response to your invitation for television queries. May I ask what you look for in a project at this stage?\n\nThank you."
    };
  const offer = play?.approved ? play : undefined;
  const question = offer?.cta || "Who would be the best person to ask about this?";
  if (channel === "Call")
    return {
      subject: "",
      body: ["Hi, is this a good time for a quick question?", offer?.offer, question]
        .filter(Boolean)
        .join("\n\n")
    };
  return {
    subject: "A quick question for your team",
    body: [
      "Hello,",
      offer?.offer,
      question,
      "Thank you,",
      offer?.senderName,
      offer?.senderCompany,
      offer?.postalAddress,
      offer?.optOutText
    ]
      .filter(Boolean)
      .join("\n\n")
  };
}

const outsideQuery =
  /@|:\/\/|\bwww\.|\b(?:attach\w*|enclos\w*|scripts?|screenplays?|decks?|materials?|pdfs?|files?|loglines?|synops(?:is|es)|treatments?|bibles?|samples?|trailers?|links?|download\w*|upload\w*|phone\w*|calls?|calling|email\w*|e-mail\w*|text me|dm me|meetings?|zoom|mailing|send (?:over|along|you|more)|forward (?:our|my|more))\b/i;

export function ProspectOutreach({
  selected,
  detail,
  state,
  play,
  runId,
  onError,
  reload
}: {
  selected: ProspectPackage;
  detail: Detail;
  state: ReturnType<typeof outreachState>;
  play?: SalesPlay;
  runId?: string;
  onError: (message: string) => void;
  reload: () => void;
}) {
  const { tv, staleDraft, routes, evidence, usableDraft, usableCall } = state;
  const [selectedRoute, setSelectedRoute] = useState(routes[0].label);
  const route = routes.find((item) => item.label === selectedRoute) ?? routes[0];
  const channel = route.channel;
  const [edits, setEdits] = useState<Partial<Record<Channel, { subject: string; body: string }>>>(
    {}
  );
  const [reviewed, setReviewed] = useState(false);
  const [pending, setPending] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string>();
  const active = useRef(false);
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);
  const model = channel === "Call" ? usableCall : usableDraft;
  const draft = model ? selected.draft : undefined;
  const initial = draft
    ? channel === "Call" && selected.callBrief
      ? {
          subject: "",
          body: [selected.callBrief.opener, ...selected.callBrief.discoveryQuestions].join("\n\n")
        }
      : { subject: draft.subject, body: draft.body }
    : starter(channel, tv, play);
  const current = edits[channel] ?? initial;
  const edited = current.body !== initial.body || current.subject !== initial.subject;
  const text =
    channel === "Email"
      ? `Subject: ${current.subject.trim()}\n\n${current.body.trim()}`
      : current.body.trim();
  const queryError = tv && (outsideQuery.test(text) || !/\bquer(?:y|ies)\b/i.test(text));
  const allowed =
    reviewed &&
    current.body.trim() &&
    (channel !== "Email" || current.subject.trim()) &&
    !queryError;
  const resetReview = () => {
    setReviewed(false);
    setCopied(false);
  };
  const change = (update: Partial<typeof current>) => {
    setEdits({ ...edits, [channel]: { ...current, ...update } });
    resetReview();
  };
  const act = async (action: "copy" | "open") => {
    if (!isDesktopRuntime || pending || (action === "copy" && !allowed)) return;
    setPending(true);
    try {
      await workspace.validate(selected.account.id, runId, detail.token, draft?.id);
    } catch (reason) {
      if (active.current) {
        setError(String(reason));
        setPending(false);
      }
      return;
    }
    if (!active.current) return;
    try {
      if (action === "copy") {
        await navigator.clipboard.writeText(text);
        if (active.current) setCopied(true);
      } else if (route.url) openExternal(route.url, onError);
    } catch (reason) {
      if (active.current) onError(`Could not copy. ${String(reason)}`);
    } finally {
      if (active.current) setPending(false);
    }
  };
  return (
    <section className="panel span-2 review-panel" aria-label="Prepare outreach">
      <h3>{tv ? "Written query only" : "Prepare outreach"}</h3>
      {staleDraft && <p className="review-warning">Previous draft blocked. {staleDraft}</p>}
      {error ? (
        <div role="alert">
          {error}{" "}
          <button type="button" className="button secondary" onClick={reload}>
            Review again
          </button>
        </div>
      ) : (
        <fieldset disabled={pending}>
          <div className="review-buttons">
            {routes.map((item) => (
              <button
                type="button"
                aria-pressed={item.label === route.label}
                key={item.label}
                onClick={() => {
                  setSelectedRoute(item.label);
                  resetReview();
                }}
              >
                {item.channel}
                {routes.filter((other) => other.channel === item.channel).length > 1 &&
                  ` · ${item.label}`}
              </button>
            ))}
          </div>
          <strong>{route.label}</strong>
          {tv && (
            <p>
              Follow the official query instructions. Do not include materials, links, attachments
              or alternate contact instructions.
            </p>
          )}
          <details>
            <summary>Why this channel</summary>
            <Quotes ids={route.cited} evidence={evidence} />
          </details>
          <p>
            {edited
              ? "Manual edits · Unverified"
              : draft
                ? "Local model draft · Check each claim"
                : "Manual starter · Unverified"}{" "}
            · Edits reset when the record changes or you leave. Nothing is sent.
          </p>
          {channel === "Email" && (
            <label>
              Subject
              <input
                value={current.subject}
                onChange={(event) => change({ subject: event.target.value })}
              />
            </label>
          )}
          <label>
            {channel === "Call"
              ? "Call opener and questions"
              : channel === "Form"
                ? "Form text"
                : "Email body"}
            <textarea
              rows={7}
              value={current.body}
              onChange={(event) => change({ body: event.target.value })}
            />
          </label>
          {draft && (
            <details>
              <summary>Original draft sources</summary>
              {channel === "Call" && selected.callBrief ? (
                <Quotes ids={selected.callBrief.evidenceIds} evidence={evidence} />
              ) : (
                draft.claimEvidence.map((claim) => (
                  <div key={claim.claim}>
                    <strong>{claim.claim}</strong>
                    <Quotes ids={claim.evidenceIds} evidence={evidence} />
                  </div>
                ))
              )}
            </details>
          )}
          {queryError && (
            <p role="alert">
              Keep this to a written query. Remove materials and other contact instructions.
            </p>
          )}
          <label className="review-toggle">
            <input
              type="checkbox"
              checked={reviewed}
              onChange={(event) => setReviewed(event.target.checked)}
            />
            I reviewed the wording, evidence and approved contact channel.
          </label>
          <div className="review-field-row">
            <button
              className="button primary"
              type="button"
              onClick={() => void act("copy")}
              disabled={!allowed}
            >
              {channel === "Call"
                ? "Copy call notes"
                : channel === "Form"
                  ? "Copy form text"
                  : "Copy email"}
            </button>
            {route.url && (
              <button className="button secondary" type="button" onClick={() => void act("open")}>
                Open official form ↗
              </button>
            )}
            {copied && (
              <small role="status">Copied for manual use. Contact has not been recorded.</small>
            )}
          </div>
        </fieldset>
      )}
    </section>
  );
}
