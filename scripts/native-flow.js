// Injected once per page by the isolated, offline native runner. Only reporting
// uses IPC directly. All actions below go through the same controls as a user.
(async () => {
  if (location.protocol !== "tauri:" || location.hostname !== "localhost" || window !== window.top)
    return;
  const key = "prospector.nativeFlow";
  if (!sessionStorage.getItem(key)) localStorage.removeItem("prospector.activeProject");
  if (document.readyState === "loading") {
    await new Promise((resolve) =>
      document.addEventListener("DOMContentLoaded", resolve, { once: true })
    );
  }
  if (!window.__TAURI_INTERNALS__) return;
  const second = "Fixture television project";
  const note = "Fixture review. Confirm after-hours coverage.";
  const firstCompany = "Liberty Plumbing";
  const field = '[aria-label="Prospect review"]';
  const outreach = '[aria-label="Prepare outreach"]';
  const report = (message, status = "step") =>
    window.__TAURI_INTERNALS__.invoke("e2e_report", { message, status });
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const one = (selector) => document.querySelector(selector);
  const text = (node) => node?.textContent.replace(/\s+/g, " ").trim() ?? "";
  const named = (selector, name) =>
    Array.from(document.querySelectorAll(selector)).find((node) => text(node) === name);
  const button = (label, scope = "main") => named(`${scope} button`, label);
  const usable = (node) => node && !node.matches(":disabled") && node.getClientRects().length;
  let useQwen = false;
  let step = "starting the isolated smoke test";
  let deadline = Date.now() + 120000;
  const check = (test, message) => {
    if (!test) throw new Error(message);
  };
  const wait = async (description, read, ms = 12000) => {
    step = description;
    const until = Math.min(deadline, Date.now() + ms);
    do {
      const error = one(".alert.error, main [role=alert]");
      check(!error, text(error).slice(0, 360));
      const result = read();
      if (result) return result;
      await sleep(60);
    } while (Date.now() < until);
    throw new Error("Timed out");
  };
  async function click(label, scope) {
    const target = await wait(`clicking ${label}`, () => {
      const node = button(label, scope);
      return usable(node) && node;
    });
    target.click();
    await sleep(0);
  }
  async function input(selector, value) {
    const node = await wait(`editing ${selector}`, () => {
      const el = one(selector);
      return usable(el) && el;
    });
    // Bypass React's own value tracker so its normal onChange handler runs.
    const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(node), "value").set;
    setter.call(node, value);
    node.dispatchEvent(new Event("input", { bubbles: true }));
    node.dispatchEvent(new Event("change", { bubbles: true }));
    await sleep(0);
    // Switching a controlled project select reloads the webview. Verify the
    // selected option on the next page rather than in the outgoing React tree.
    if (node.tagName !== "SELECT")
      check(!node.isConnected || node.value === value, "Input did not retain the fixture value");
  }
  async function nav(label) {
    const target = await wait(`opening ${label}`, () =>
      Array.from(document.querySelectorAll("nav button")).find((el) => text(el).endsWith(label))
    );
    target.click();
    await sleep(0);
  }
  async function search(company, domain, query, tv) {
    await nav("Discover");
    await input(".prompt-form textarea", query);
    await input('[aria-label="Search geography"]', "United States");
    await click("Build search plan");
    await wait("reviewing the unapproved plan", () => one(".search-receipt .lane-list strong"));
    check(!one(".discovery-window"), "Search started before review");
    const ranges = document.querySelectorAll(".discovery-rating button");
    check(
      ranges.length === 3 && ranges[0].getAttribute("aria-pressed") === "true",
      "Missing shortlist defaults"
    );
    ranges[2].click();
    await wait(
      "checking wider range before approval",
      () => ranges[2].getAttribute("aria-pressed") === "true" && !one(".discovery-window")
    );
    if (tv) {
      check(
        one(".discovery-policy") && /scripts or attachments/i.test(text(one(".discovery-policy"))),
        "Expected the TV query permission warning"
      );
    }
    const area = one('[aria-label="Company websites for this plan"]');
    const panel = area?.closest("details");
    check(panel, "Checked website import is missing");
    if (!panel.open) panel.querySelector("summary").click();
    await input(
      '[aria-label="Company websites for this plan"]',
      `Company,Website\n${company},https://${domain}/`
    );
    await report(`${company} plan reviewed. Checking one fixture site`);
    await click("Approve plan and check websites", ".search-receipt");
    await wait(
      `finishing the ${company} site check`,
      () => text(one(".discovery-phase [role=status]")).startsWith("Finished"),
      35000
    );
    await wait(
      `checking the shortlist for ${company}`,
      () => text(one('.discovery-list[aria-label="Shortlist"] .discovery-row strong')) === company
    );
    await wait("inspecting a matching source excerpt", () =>
      Array.from(document.querySelectorAll(".discovery-claims .discovery-quote")).some(
        (quote) =>
          text(quote.querySelector("blockquote")).length > 5 &&
          quote.querySelector("figcaption button")?.title.includes(domain)
      )
    );
    if (!tv) {
      const contact = Array.from(document.querySelectorAll(".discovery-evidence summary")).find(
        (el) => text(el).includes("dispatch@libertyplumbing.example")
      );
      check(contact, "Published email is missing");
      if (!contact.parentElement.open) contact.click();
      check(contact.parentElement.querySelector("blockquote"), "Contact citation is missing");
      await click("Export verified contact", ".discovery-evidence");
      await wait("saving the verified channel locally", () =>
        text(one(".discovery-evidence [role=status]")).includes("Saved locally")
      );
      await click("Wrong office", ".discovery-evidence");
      await wait("previewing the affected office", () =>
        text(one(".review-preview")).includes(company)
      );
      check(one(".discovery-route"), "Preview changed eligibility");
      await click("Apply correction", ".review-preview");
      await wait(
        "withholding the corrected channel",
        () => button("Undo correction", ".discovery-evidence") && !one(".discovery-route")
      );
      check(!button("Export verified contact"), "A held route was exportable");
      await click("Undo correction", ".discovery-evidence");
      await click("Confirm undo", ".review-preview");
      await wait("rechecking original citations after undo", () => one(".discovery-route"));
      await report("Verified contact exported locally, held, and restored after undo");
    }
    await input('[aria-label="Filter companies"]', "unmatched-company");
    await wait(
      "hiding unrelated results",
      () => !one(".discovery-row") && !one(".discovery-evidence")
    );
    await click("Clear filters", ".discovery-tools");
    // Imported seeds start saved. Exercise both bookmark transitions.
    await click("Remove from saved", ".discovery-reader-bar");
    await click("Save prospect", ".discovery-reader-bar");
    await wait(
      "verifying saved prospect and cited route",
      () => button("Remove from saved", ".discovery-reader-bar") && one(".discovery-route")
    );
    await report(`${company} shortlisted, filtered and saved with cited website evidence`);
    await click("Open prospect", ".discovery-evidence");
    await wait(
      "opening the current company and its reviewed route",
      () => text(one(".detail-hero h2")) === company && one(outreach) && one(field)
    );
  }
  async function saveReview() {
    await click("Save review", field);
    await wait(
      "saving the project review",
      () =>
        one(`${field} fieldset:not(:disabled)`) &&
        button("Save review", field)?.disabled &&
        !text(one(field)).includes("Unsaved changes")
    );
  }
  async function verifyModel(tv = false) {
    await click("Generate with Ollama", ".action-strip");
    await wait("loading draft identity form", () => one("form[role=dialog]"));
    const prefix = "form[role=dialog] .form-grid label";
    if (tv) {
      check(
        text(one(prefix)).includes("Series premise") && !one(`${prefix} textarea`).value,
        "Private TV search appeared as a story premise"
      );
    }
    await input(
      `${prefix}:nth-child(1) textarea`,
      tv
        ? "A night dispatcher receives a distress signal from a town that disappeared decades ago"
        : "an AI receptionist for incoming plumbing service requests"
    );
    await input(`${prefix}:nth-child(2) input`, "Alex");
    await input(`${prefix}:nth-child(3) input`, "Fixture Operations");
    await input(`${prefix}:nth-child(4) textarea`, "1 Example Street, Philadelphia, PA 19000");
    await report("Approved fictional sender. Requesting a local Qwen draft");
    await click("Save & Generate", "form[role=dialog]");
    await wait(
      "checking Qwen output and original citations",
      () =>
        text(one(outreach)).includes("Local model draft") &&
        named(`${outreach} summary`, "Original draft sources"),
      205000
    );
    const body = one(`${outreach} textarea`).value;
    check(body.includes("1 Example Street") && body.includes("Alex"), "Missing sender details");
    if (tv) {
      check(
        !body.includes("Subject:") && body.split("?").length === 2,
        "Expected one question and no repeated subject"
      );
      check(
        body.includes("night dispatcher") && /television quer/i.test(body),
        "Missing inline pitch or invitation"
      );
      check(
        !/attachment|screenplay|@|https?:|plumbing/i.test(body),
        "TV draft expanded permission or crossed projects"
      );
    }
    const wordCount = body.trim().split(/\s+/).length;
    check(wordCount >= 60 && wordCount <= 120, "Model draft word count out of bounds");
    const citations = named(`${outreach} summary`, "Original draft sources").parentElement;
    if (!citations.open) citations.querySelector("summary").click();
    check(citations.querySelector("blockquote"), "Draft source quote missing");
    check(button("Copy email", outreach)?.disabled, "Generated copy bypassed manual review");
    check(!one(`${field} input[type=date]`), "Generation was counted as contact");
    await report("Real Qwen draft persisted with citations and footer, awaiting manual review");
  }
  async function firstProject() {
    check(one("select#active-project").options.length === 1, "Expected a clean test project");
    await search(
      firstCompany,
      "libertyplumbing.example",
      "I sell an AI receptionist to plumbers",
      false
    );
    check(button("Copy email", outreach)?.disabled, "Manual review must precede copy");
    check(!one(`${field} input[type=date]`), "Follow-up offered before contact");
    if (useQwen) await verifyModel();
    await click("Worth pursuing", field);
    await input(`${field} textarea`, note);
    await saveReview();
    await report("Decision and private note saved. Recording fictional contact");
    await click("contacted", ".outcome-grid");
    await wait(
      "enabling follow-up after recorded contact",
      () =>
        button("contacted", ".outcome-grid")?.getAttribute("aria-pressed") === "true" &&
        usable(one(`${field} input[type=date]`)) &&
        button("Draft follow-up", ".action-strip")
    );
    await report("Contact recorded. Checking follow-up date entry");
    const now = new Date();
    const date = new Date(now.getTime() - now.getTimezoneOffset() * 60000)
      .toISOString()
      .slice(0, 10);
    await input(`${field} input[type=date]`, date);
    await wait(
      "confirming the selected follow-up date",
      () => one(`${field} input[type=date]`)?.value === date && usable(button("Save review", field))
    );
    await report("Follow-up date entered. Saving the review");
    await saveReview();
    await report("Review saved. Checking the due follow-up in Today");
    await nav("Today");
    const due = ".today-tasks .today-pane:first-child";
    await click(firstCompany, due);
    await wait(
      "reopening the due follow-up",
      () =>
        one(`${field} textarea`)?.value === note &&
        one(`${field} input[type=date]`)?.value === date &&
        button("Worth pursuing", field)?.getAttribute("aria-pressed") === "true" &&
        one(outreach)
    );
    await report("Decision, notes, contact and follow-up persisted and reopened from Today");
    await click("Do not contact", ".action-strip");
    await wait(
      "blocking outreach after suppression",
      () =>
        button("Remove suppression", ".action-strip") &&
        named(".prospect-detail h3", "Outreach on hold") &&
        button("Generate with Ollama", ".action-strip")?.disabled &&
        !one(outreach)
    );
    await nav("Today");
    await wait(
      "removing the suppressed follow-up from Today",
      () => one(due) && !one(`${due} article`) && text(one(`${due} h2 span`)) === "0"
    );
    await report("Suppression blocked outreach and removed the due follow-up");
    await click("+ New project", ".project-picker");
    await input("input#active-project", second);
    sessionStorage.setItem(key, JSON.stringify({ phase: "second", deadline }));
    await click("Save", ".project-picker");
  }
  async function secondProject() {
    await nav("Prospects");
    await wait("checking empty project library", () => one(".empty-orbit"));
    await nav("Today");
    await wait("checking empty Today lists", () => one(".today-tasks"));
    check(!one(".today article"), "Another project's searches or follow-ups leaked");
    await report("Second project opened with separate prospects, activity and searches");
    await search(
      "Harbor Films",
      "harborfilms.example",
      "Find TV production companies that accept open queries for television pilots",
      true
    );
    check(
      text(one(`${outreach} h3`)) === "Written query only" && !button("Call", outreach),
      "TV route offered something other than a written query"
    );
    check(!text(one(".prospect-layout")).includes(firstCompany), "First project's prospect leaked");
    await report("TV policy and written query route checked in the second project");
    if (useQwen) await verifyModel(true);
    sessionStorage.setItem(key, JSON.stringify({ phase: "return", deadline }));
    await input("select#active-project", "default");
  }
  async function verifyReturn() {
    // The initial inbox request selects Today on a returning project.
    await wait("restoring the saved search on Today", () => one(".today article"));
    await nav("Prospects");
    await wait(
      "confirming the previous project's saved review",
      () =>
        text(one(".detail-hero h2")) === firstCompany &&
        one(`${field} textarea`)?.value === note &&
        button("Remove suppression", ".action-strip") &&
        named(".prospect-detail h3", "Outreach on hold")
    );
    check(
      !text(one(".prospect-layout")).includes("Harbor Films"),
      "Second project's prospect leaked"
    );
    sessionStorage.removeItem(key);
    await report(
      "Both project libraries stayed isolated. Notes and suppression survived reload.",
      "pass"
    );
  }
  try {
    // A normal app has no reporting command. Never act unless the test host acknowledges.
    useQwen = await report("Native fixture runner connected");
    if (useQwen) deadline = Date.now() + 360000;
    const state = JSON.parse(sessionStorage.getItem(key) || "{}");
    deadline = state.deadline ?? deadline;
    await wait("loading the fixture project", () => {
      const project = one("select#active-project");
      return (
        project?.options.length &&
        (state.phase === "second"
          ? text(project.selectedOptions[0]) === second
          : project.value === "default")
      );
    });
    if (state.phase === "return") return await verifyReturn();
    await wait("loading the initial dashboard", () => one(".capability-row .badge"));
    if (state.phase === "second") await secondProject();
    else await firstProject();
    // A successful switch unloads this page and the next invocation resumes it.
    await wait("reloading the project", () => false, 15000);
  } catch (error) {
    await report(`${step} — ${error.message}`, "fail").catch(() => {});
  }
})();
