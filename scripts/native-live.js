// Injected only in the isolated native test bundle. No data commands from
// the driver, only normal controls and a private reporting channel.
(async () => {
  if (location.protocol !== "tauri:" || location.hostname !== "localhost" || window !== window.top)
    return;
  const { phase, geography, query } = window.__PROSPECTOR_LIVE__;
  localStorage.removeItem("prospector.activeProject");
  if (document.readyState === "loading")
    await new Promise((resolve) =>
      document.addEventListener("DOMContentLoaded", resolve, { once: true })
    );
  const one = (selector) => document.querySelector(selector);
  const text = (el) => el?.textContent.trim().replace(/\s+/g, " ") ?? "";
  const button = (name, scope = "main") =>
    Array.from(document.querySelectorAll(`${scope} button`)).find(
      (el) => text(el) === name && !el.disabled
    );
  const report = (event, data = {}, status = "step") =>
    window.__TAURI_INTERNALS__.invoke("e2e_report", {
      status,
      message: JSON.stringify({ phase, event, at: Date.now(), ...data })
    });
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const check = (condition, reason) => {
    if (!condition) throw new Error(reason);
  };
  let step = "loading";
  const health = () => {
    const error = one(".alert.error, main [role=alert]");
    check(!error, text(error).slice(0, 360));
  };
  const wait = async (reason, read, timeout = 60000) => {
    step = reason;
    const end = Date.now() + timeout;
    do {
      health();
      const value = read();
      if (value) return value;
      await sleep(100);
    } while (Date.now() < end);
    throw new Error("Control did not become available");
  };
  const click = async (name, scope) => (await wait(name, () => button(name, scope))).click();
  const input = async (selector, value) => {
    const node = await wait("loading input", () => one(selector));
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(node), "value").set.call(node, value);
    node.dispatchEvent(new Event("input", { bubbles: true }));
    await sleep(0);
    check(node.value === value, "Input did not retain the requested value");
  };
  const stages = ["discovered", "checked", "qualified", "shortlist"];
  const stats = () => {
    const root = one(".discovery-window");
    const values = Object.fromEntries(
      stages.map((name) => [name, Number(one(`[data-stage="${name}"]`)?.dataset.count)])
    );
    check(
      stages.every((key) => Number.isInteger(values[key]) && values[key] >= 0),
      "Missing stage totals"
    );
    check(root.dataset.market === "original", "Related markets leaked into original totals");
    const candidates = Number(root.dataset.candidates ?? values.discovered);
    const confirmed = Number(
      root.dataset.confirmed ?? one('[data-stage="confirmed"]')?.dataset.count ?? -1
    );
    check(
      Number.isInteger(candidates) &&
        candidates === values.discovered &&
        Number.isInteger(confirmed) &&
        confirmed >= 0 &&
        confirmed <= candidates,
      "Invalid candidate or confirmed operator count"
    );
    const shortlist = one('.discovery-list[aria-label="Shortlist"][aria-busy="false"]');
    return {
      shortlistIds: shortlist
        ? Array.from(shortlist.querySelectorAll(".discovery-row"), (row) => row.dataset.id)
        : null,
      candidates,
      confirmed,
      run: root.dataset.runId,
      status: root.dataset.runStatus,
      importing: root.dataset.importing === "true",
      ...values
    };
  };
  const ready = () => one('.discovery-window[data-loading="false"]');
  // The terminal progress event and final SQLite page arrive separately.
  // A transient empty local list must not be frozen as a completed search.
  const settled = async (run, minimum) => {
    let previous;
    let since;
    return wait("waiting for the final results page", () => {
      if (!ready()) {
        previous = undefined;
        return false;
      }
      const page = stats();
      check(page.run === run, "Search changed while loading the last page");
      if (page.status !== "complete" || page.candidates < minimum) {
        previous = undefined;
        return false;
      }
      const fingerprint = JSON.stringify(page);
      if (fingerprint !== previous) {
        previous = fingerprint;
        since = Date.now();
        return false;
      }
      // Wait through a full 1.5 second results refresh interval.
      return Date.now() - since >= 2000 && page;
    });
  };
  try {
    check(!(await report("connected")), "The live test must run without a model");
    await wait("isolated default project", () => one("select#active-project")?.value === "default");
    if (phase !== "research" && phase !== "resume") {
      await wait("checking empty dashboard", () => one(".capability-row .badge"));
      check(!one(".recent-runs button, .discovery-window"), "The test requires a fresh project");
      if (query) await input(".prompt-form textarea", query);
      else {
        await click("AI receptionist for trades");
        await wait("checking both original audiences", () =>
          /plumbing and HVAC/i.test(one(".prompt-form textarea")?.value)
        );
      }
      if (geography !== "United States") await input('[aria-label="Search geography"]', geography);
      check(one('[aria-label="Search geography"]')?.value === geography, "Unexpected geography");
      check(one('[aria-label="Result limit"]')?.value === "10", "Unexpected shortlist limit");
      await click("Build search plan");
      await wait("checking the search plan", () => one(".search-receipt .lane-list strong"));
      const plan = text(one(".receipt-summary"));
      check(
        (query || (/plumb/i.test(plan) && /hvac/i.test(plan))) && plan.includes(geography),
        "Wrong original targets"
      );
      check(!one(".discovery-window"), "Started before approval");
      await report("approve", { plan });
      await click("Start search · 10 shortlist slots");
    } else {
      const discover = await wait("returning to Discover", () =>
        Array.from(document.querySelectorAll("nav button")).find((el) =>
          text(el).endsWith("Discover")
        )
      );
      discover.click();
      await wait("reopening the active search", () => {
        if (one(".today")) discover.click();
        return one(".discovery-window");
      });
    }
    await wait("loading original-market counts", ready);
    const first = stats();
    await report("opened", first);
    let last = 0;
    const once = new Set();
    let early = false;
    let candidates = first.candidates;
    while (true) {
      step = "watching live results";
      health();
      if (!ready()) {
        await sleep(200);
        continue;
      }
      const observed = stats();
      candidates = Math.max(candidates, observed.candidates);
      const s = observed.status === "complete" ? await settled(first.run, candidates) : observed;
      check(s.run === first.run && s.shortlist <= 10, "Search identity or shortlist limit changed");
      if (s.status === "complete" && s.shortlistIds === null) {
        one('[data-stage="shortlist"]').click();
        await wait("loading completed shortlist", () => ready() && stats().shortlistIds !== null);
        continue;
      }
      if (s.status === "complete" || (s.candidates >= 2000 && s.qualified >= 50))
        check(
          s.shortlistIds?.length === s.shortlist &&
            s.shortlistIds.every(Boolean) &&
            new Set(s.shortlistIds).size === s.shortlist,
          "Missing or duplicate shortlist IDs at a scored milestone"
        );
      if (phase !== "snapshot" && !early && s.candidates >= 2000 && s.qualified >= 50) {
        await report("early", {
          ...s,
          releaseReady: (s.confirmed >= 2000 && s.qualified >= 60) || s.status === "complete"
        });
        early = true;
      }
      const checkpoint =
        (phase === "resume" || phase === "diagnostic") &&
        ((s.confirmed >= 2000 && s.qualified >= 60) || s.status === "complete");
      if (checkpoint) await report("checkpoint", s);
      if (Date.now() - last > 15000) {
        await report("progress", s);
        last = Date.now();
      }
      for (const [name, value] of [
        ["qualified", 3],
        ["candidates", 2000],
        ["confirmed", 2000],
        ["qualified", 50],
        ["qualified", 60]
      ]) {
        const key = `${name}-${value}`;
        if (s[name] < value || once.has(key)) continue;
        once.add(key);
        await report(key, s);
      }
      if (phase === "snapshot" && s.status === "complete")
        return await report("snapshot", s, "pass");
      if (phase === "import" && s.status === "running" && s.discovered > 0 && s.importing)
        return await report("quit-import", s, "restart");
      if (
        phase === "research" &&
        s.status === "running" &&
        s.checked > first.checked &&
        s.checked < s.discovered
      )
        return await report("quit-research", s, "restart");
      if (checkpoint) {
        if (s.qualified < 11) return await report("shortfall", s, "fail");
        if (s.status === "running") {
          await wait(
            "confirming continued work after checkpoint",
            () => {
              if (!ready()) return false;
              const next = stats();
              return (
                next.run === s.run &&
                (next.status === "complete" ||
                  next.checked > s.checked ||
                  next.candidates > s.candidates ||
                  next.qualified > s.qualified)
              );
            },
            180000
          );
          await report("continued", stats());
        }
        break;
      }
      check(s.status === "running", "Search stopped before the required checkpoint");
      await sleep(300);
    }
    one('[data-stage="qualified"]').click();
    const rows = () =>
      Array.from(
        document.querySelectorAll(
          '.discovery-list[aria-label="Qualified"][aria-busy="false"] .discovery-row'
        )
      );
    const row = await wait("finding the eleventh qualified result", () => rows()[10]);
    const id = row.dataset.id;
    const name = text(row.querySelector("strong"));
    row.querySelector("button").click();
    const selected = () => one(".discovery-evidence")?.dataset.id === id;
    await wait(
      "checking rank 11 evidence",
      () => selected() && one(".discovery-claims blockquote") && one(".discovery-route blockquote")
    );
    await click("Save prospect", ".discovery-reader-bar");
    await wait(
      "checking saved company",
      () => selected() && button("Remove from saved", ".discovery-reader-bar")
    );
    await report("saved-rank-11", { id, ...stats() });
    await input('[aria-label="Filter companies"]', name);
    const same = await wait(
      "finding the saved company across the whole pool",
      () =>
        ready() &&
        Array.from(document.querySelectorAll(".discovery-row")).find(
          (el) => el.dataset.id === id && /Saved/.test(text(el))
        )
    );
    same.querySelector("button").click();
    await wait(
      "reopening its current contact",
      () => selected() && one(".discovery-route blockquote")
    );
    await click("Open prospect", ".discovery-evidence");
    await wait(
      "checking the manual review path",
      () =>
        text(one(".detail-hero h2")) === name &&
        one('[aria-label="Prospect review"]') &&
        one('[aria-label="Prepare outreach"]')
    );
    check(!button("Copy email", '[aria-label="Prepare outreach"]'), "Manual review was bypassed");
    await report("desktop-checkpoint", { id, diagnostic: phase === "diagnostic" }, "pass");
  } catch (error) {
    await report("error", { step, reason: String(error).slice(0, 440) }, "fail").catch(() => {});
  }
})();
