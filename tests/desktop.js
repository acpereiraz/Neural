// Smoke isolado. Nenhum teste envia tarefas aos provedores.
const { app } = require("electron");
const fs = require("node:fs");
const path = require("node:path");
const dir = fs.mkdtempSync(path.join(app.getPath("temp"), "neural-test-"));
const config = require("../config.json");
for (const spec of Object.values(config.warriors)) spec.cmd = ["neural-test-no-cli"];
fs.writeFileSync(path.join(dir, "config.local.json"), JSON.stringify({ warriors: config.warriors }));
fs.writeFileSync(path.join(dir, ".mcp.json"), JSON.stringify({mcpServers:{preview_fixture:{command:"never-execute"}}}));
const preferences = { "neural.projects": JSON.stringify([{ path: dir }]), "neural.cwd": dir };
fs.writeFileSync(path.join(dir, "projects.json"), JSON.stringify(preferences));
const rows = Array.from({ length: 10000 }, (_, i) => JSON.stringify({
  run: String(Math.floor(i / 2)), type: i % 2 ? "run_end" : "task", ts: 1, cwd: dir,
  status: "ok", attempts: 1, ms: 500, task: "Task " + i,
}));
function event(run, type, fields) {
  rows.push(JSON.stringify({ run, type, ts: 1, cwd: dir, ...fields }));
}
const now = Date.now() / 1000;
event("quota", "plan_usage", { ts: now, warrior: "claude", window: { group: "", minutes: 300, reset: now + 3600, left: 23 } });
event("quota", "plan_usage", { ts: now, warrior: "claude", window: { group: "", minutes: 10080, reset: now - 5, left: 0 } });
for (const state of ["blocked", "error"]) {
  event(state, "task", { task: state });
  event(state, "run_end", { status:state, attempts:1, ms:500 });
}
event("p", "plan_start", { task: "Parallel" });
event("p", "planned", { subtasks: ["API", "API web"], deps: [[], [0]], receipts: true, reused: { 0: "ok" } });
event("child", "task", { parent: "p", part: 1, task: "API web" });
for (const attempt of [1, 2]) {
  const worker = { attempt, agent: "Astra", level: 6, warrior: "chatgpt" };
  event("child", "dispatch", worker);
  event("child", "result", { ...worker, status: attempt === 1 ? "escalate" : "ok", tokens: 10, ms: 100 });
}
event("child", "action", { warrior: "chatgpt", tool: "command", target: "git status --short" });
event("child", "run_end", { status: "ok", attempts: 2 });
event("p", "part_ready", { part: 1 });
event("p", "plan_end", { status: "ok" });
fs.writeFileSync(path.join(dir, "events.jsonl"), rows.join("\n"));

async function checkDesktop() {
  const q = s => document.querySelector(s);
  const check = (condition, message) => { if (!condition) throw Error(message); };
  async function until(condition, message) {
    const end = performance.now() + 20000;
    while (!condition()) {
      check(performance.now() < end, message);
      await new Promise(resolve => setTimeout(resolve, 50));
    }
  }
  await until(() => q('[data-sel="p"]'), "History did not reach event 10000");
  const replay = Math.round(performance.now());
  check(window.neural.projectState()["neural.cwd"] === q("#cwd").value, "Project migration");
  check(!window.neural.saveProjects({ "neural.projects": JSON.stringify([{ path: ".." }]) }), "Unbound folder accepted");
  check(!q("#scene canvas"), "WebGL started on welcome");
  check(q("#welcomeMesh").dataset.ready && getComputedStyle(q(".w-cli")).fontSize === "14px", "Missing compact welcome");
  check(q('#conn.on use[href="#i-pulse"]'), "Local core not connected");
  for (const [id, icon] of Object.entries({ blocked:"pause", error:"warn" })) {
    check(q(`[data-sel="${id}"] .run-state[aria-label] use[href="#i-${icon}"]`), "Wrong task icon for " + id);
  }
  await until(() => !q("#wRecheck").disabled, "Initial provider check pending");
  const fetchBeforeCheck = window.fetch;
  try {
    window.fetch = (url, opts) => {
      if (!url.startsWith("/doctor/")) return fetchBeforeCheck(url, opts);
      const name = url.split("/").pop();
      return Promise.resolve(Response.json({ name, found:true, ok:name !== "claude" }));
    };
    q("#wRecheck").click();
    check(q(".w-state .spinning"), "No progress during provider check");
    await until(() => !q("#wRecheck").disabled, "Provider check pending");
    check(document.querySelectorAll('.w-state.ok use[href="#i-check"]').length === 2 &&
      q('.w-state use[href="#i-offline"]'), "Welcome connection icons missing");
    check(q("#aiBtn .provider-count").textContent.includes("2/3") &&
      q('#aiBtn .inactive[title*="Claude"] use[href="#i-offline"]'), "Wrong provider summary");
  } finally { window.fetch = fetchBeforeCheck; }
  q("#welcome").close();
  q("#mcOpen").click();
  await until(() => q("#mcList p"), "MCP registry unavailable");
  check(q("#mcLog").textContent.includes("git status --short"), "Command missing in terminal");
  const link = [...q("#mcCatalog").querySelectorAll(".mc-item")].find(row => row.textContent.includes("preview_fixture"));
  check(link, "Missing Claude project MCP");
  link.querySelector("button").click();
  check(q("#mcCmd").disabled, "Imported command must stay outside the renderer");
  q("#mcForm").requestSubmit();
  await until(() => q("#mcList").textContent.includes("preview_fixture"), "Project link not saved");
  q("#mcDemo").click();
  await until(() => q("#mcList").textContent.includes("neural_demo"), "MCP demo was not saved");
  const demoAction = a => [...q("#mcList").querySelectorAll(".mc-item")].find(row => row.textContent.includes("neural_demo")).querySelector('[data-mc="' + a + '"]');
  demoAction("Test").click();
  await until(() => q("#mcList").textContent.includes("neural_ping"), "MCP tool discovery failed");
  demoAction("Edit").click();
  q('#mcForm input[value="claude"]').click();
  q("#mcForm").requestSubmit();
  await until(() => q("#mcForm").hidden && q("#mcList").textContent.includes("Claude"), "MCP provider not saved");
  q("#mcClose").click();
  q("#plansBtn").click();
  check(q("#planMini").textContent.includes("23%"), "Active limit missing or expired limit shown");
  check(q("#planDetail").querySelectorAll("section").length === 3, "Missing plan details");
  await until(() => q("#planDetail").querySelectorAll(".route-tag").length === 3, "Missing routing badges");
  check(q("#planDetail").querySelectorAll(".route-summary b").length === 3, "Missing tier choices");
  check(q("#planDetail").querySelectorAll(".route-note").length === 3, "Missing routing reasons");
  check(q("#planMini").querySelectorAll(".route-tag").length === 3, "Missing compact badges");
  check([...q("#planMini").querySelectorAll(".route-icon")].every(x => x.querySelector("svg") && x.getAttribute("aria-label")), "Routing icons need accessible labels");
  const refresh = q("#plansRefresh"), originalFetch = window.fetch;
  const loadBalance = async (left, age = 0) => {
    await until(() => !refresh.disabled, "Balance refresh stuck");
    window.fetch = (url, opts) => {
      if (url !== "/usage/chatgpt") return originalFetch(url, opts);
      if (left === null) return Promise.resolve(new Response(null, { status:503 }));
      return Promise.resolve(Response.json({ checked:Date.now()/1000 - age,
        windows:[{ group:"fixture", minutes:300, reset:Date.now()/1000 + 3600, left }] }));
    };
    refresh.click();
    await until(() => !refresh.disabled, "Balance refresh did not complete");
  };
  try {
    await loadBalance(47);
    await loadBalance(null);
    check(q("#planMini").textContent.includes("47%") && q("#planMini .plan-alert"), "Failed refresh lost previous balance");
    await loadBalance(47, 200);
    check(!q("#planMini").textContent.includes("47%") && q("#planDetail").textContent.includes("47%"), "Stale balance shown as live or missing from history");
    await loadBalance(46);
    check(q("#planMini").textContent.includes("46%") && !q("#planMini .plan-alert"), "Balance failed to recover");
  } finally { window.fetch = originalFetch; }
  q("#plansClose").click();
  q(".top-menu summary").click();
  check(q(".top-menu details").open, "File menu did not open");
  const popup = q(".top-popup"), rect = popup.getBoundingClientRect();
  const handle = q('.rsz[data-var="navw"]');
  const previousLeft = handle.style.left;
  handle.style.left = (rect.left + 35) + "px";
  const atMenu = document.elementFromPoint(rect.left + 35, rect.top + 12);
  check(popup.contains(atMenu), "Resize handle overlays the file menu");
  handle.style.left = previousLeft;
  check(q('[data-action="folder"]') && q('[data-edit="paste"]'), "Menu actions missing");
  q(".top-menu summary").click();
  q("#cfgNav").click();
  q('[data-view="stats"]').click();
  await until(() => q("#page .figs"), "Metrics unavailable");
  q("#setClose").click();
  q('[data-sel="p"]').click();
  check(document.activeElement === q("#convTitle"), "Focus lost after opening a conversation");
  check(!q('#runs [role="listitem"]') && !q("#runs .run-state:not([aria-label])"), "History items not announced as buttons with status");
  check(q("#palette").getAttribute("aria-label") && q("#convState").getAttribute("role") === "status", "Unnamed palette or silent status");
  q("#navBtn").click();
  await new Promise(resolve => setTimeout(resolve));  // o MutationObserver roda depois do clique
  check(q("#navBtn").getAttribute("aria-expanded") === "true", "Menu state not exposed");
  q("#navBtn").click();
  q("#t-plan").click();
  await until(() => document.querySelectorAll("#p-rev li.ok").length === 2, "Part receipts missing");
  check(q("#p-rev").textContent.includes("API web"), "Wrong plan order");
  q("#demo").click();
  await until(() => q('[data-sel^="demo"][aria-current="true"]'), "Demo missing");
  check(q('[data-sel^="demo"] .run-state[aria-label] use[href="#i-spinner"]'), "No active task spinner");
  q("#msg").value = "first draft";
  const files = new DataTransfer();
  files.items.add(new File(["example"], "draft.txt"));
  q("#attFile").files = files.files;
  q("#attFile").dispatchEvent(new Event("change"));
  q("#newTask").click();
  check(!q("#msg").value && !q(".att"), "Draft leaked");
  q('[data-sel^="demo"]').click();
  await until(() => q(".att"), "Attachment missing");
  check(q("#msg").value === "first draft", "Draft lost");
  const context = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (kind, ...args) {
    return kind.includes("webgl") ? null : context.call(this, kind, ...args);
  };
  q("#brainNav").click();
  await until(() => q("#scene button"), "No WebGL fallback");
  q("#scene button").click();
  q('[data-sel="p"]').click();
  q("#brainNav").click();
  await until(() => q('#scene [data-node="6"]'), "Agent missing");
  q('#scene [data-node="6"]').click();
  check(q("#agent .agent-status") && getComputedStyle(q("#agent .agent-status"), "::before").width === "8px", "Brain status indicator changed");
  check(document.querySelectorAll("#agent [data-step]").length === 2, "Repeated attempt missing");
  q("#agent [data-step]").click();
  q('[data-sel^="demo"]').click();
  await until(() => q(".dfile") && q("#keepBtn:enabled"), "Diff unavailable");
  q("#keepBtn").click();
  await until(() => q("#keepBtn:disabled"), "Review missing");
  return "PASS desktop, 10000 events rendered through the last task in " + replay + " ms";
}

function fail(error) {
  console.error(error);
  app.emit("before-quit");
  app.exit(1);
}
const timeout = setTimeout(() => fail("Desktop check timed out"), 60000);
process.env.NEURAL_SMOKE_MS = "90000";
delete process.env.NEURAL_SMOKE_JS;
app.once("browser-window-created", (_, win) => {
  win.webContents.once("did-finish-load", async () => {
    try {
      console.log(await win.webContents.executeJavaScript("(" + checkDesktop.toString() + ")()"));
      clearTimeout(timeout);
      app.quit();
    } catch (error) {
      fail(error);
    }
  });
});
require("../app/main.js");
app.setPath("userData", dir);
