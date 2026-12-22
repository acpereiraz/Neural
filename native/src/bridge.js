// The functions that the page used to get from the Electron preload script.
(() => {
  if (window !== top || location.hostname !== "127.0.0.1") return;
  const base = "http://desktop.localhost/";
  // No custom header, so the browser sends a simple request without a preflight.
  const ask = async (name, data) => (await fetch(base + name, { method: "POST", body: JSON.stringify(data ?? null) })).json();
  const askNow = (name, data) => {
    const r = new XMLHttpRequest();
    try { r.open("POST", base + name, false); r.send(JSON.stringify(data ?? null)); return JSON.parse(r.responseText); }
    catch (err) { console.error(name, err); return null; }
  };
  let bar;
  window.neural = {
    app: true,
    langs: [...navigator.languages],
    edit: command => ask("edit", command),
    projectState: () => askNow("project-state"),
    saveProjects: data => askNow("save-projects", data),
    connect: provider => ask("connect", provider),
    pickFolder: () => ask("pick-folder"),
    openPath: path => ask("open-path", path),
    notify: (title, body) => ask("notify", { title: String(title), body: String(body).slice(0, 200) }),
    theme: async dark => { bar?.style.setProperty("--symbol", dark ? "#c9cfdb" : "#20242b"); },
  };
  // Window buttons with the size and colors of the ones Electron drew over the page.
  addEventListener("DOMContentLoaded", () => {
    const style = document.createElement("style");
    style.textContent = `
      #winbar { all:unset; --symbol:#c9cfdb; position:fixed; inset:0 0 auto auto; display:flex; height:52px; -webkit-app-region:no-drag; }
      #winbar button { all:unset; width:46px; height:52px; display:grid; place-items:center; color:var(--symbol); font:10px "Segoe Fluent Icons","Segoe MDL2 Assets"; cursor:default; }
      #winbar button:hover { background:#80808033; } #winbar button:active { background:#80808055; }
      #winbar button:last-child:hover { background:#e81123; color:#fff; }`;
    document.head.append(style);
    bar = document.createElement("div");
    bar.id = "winbar"; bar.popover = "manual";
    for (const [name, glyph] of [["minimize", "\uE921"], ["maximize", "\uE922"], ["close", "\uE8BB"]]) {
      const b = document.createElement("button");
      b.textContent = glyph; b.tabIndex = -1; b.setAttribute("aria-label", name);
      b.onclick = e => { e.stopPropagation(); ask("window", name); };
      bar.append(b);
    }
    window.neuralMaximized = on => { bar.children[1].textContent = on ? "\uE923" : "\uE922"; };
    // A modal dialog makes the rest of the page inert, so the buttons follow the one on top.
    const stack = [];
    const place = () => {
      for (const d of document.querySelectorAll("dialog")) {
        const at = stack.indexOf(d);
        if (d.open && at < 0) stack.push(d);
        if (!d.open && at >= 0) stack.splice(at, 1);
      }
      const home = stack.at(-1) || document.body;
      if (bar.parentNode !== home || !bar.matches(":popover-open")) { home.append(bar); bar.showPopover(); }
    };
    new MutationObserver(place).observe(document.body, { subtree: true, attributeFilter: ["open"] });
    place();
    // Windows keeps the side and bottom borders. The page covers the top one.
    addEventListener("mousemove", e => { document.documentElement.style.cursor = e.clientY < 4 ? "ns-resize" : ""; });
    addEventListener("mousedown", e => {
      if (e.button === 0 && e.clientY < 4) { e.preventDefault(); e.stopPropagation(); ask("window", "resize"); }
    }, true);
    // Older WebView2 versions ignore app-region and send these events to the page instead.
    const title = e => e.button === 0 && e.target.closest("header, .w-bar") && !e.target.closest("button, select, summary, .top-popup, #winbar");
    addEventListener("mousedown", e => { if (title(e)) ask("window", e.detail === 2 ? "maximize" : "drag"); });
  });
})();
