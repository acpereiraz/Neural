// Neural: janela do app. O core (neural.py) roda por baixo, só em 127.0.0.1, e a janela mostra a página dele.
const { app, BrowserWindow, dialog, ipcMain, shell, Notification, screen } = require("electron");
const { spawn, execFile } = require("node:child_process");
const path = require("node:path");
const fs = require("node:fs");

const SMOKE = process.argv.includes("--smoke"); // npm run smoke: abre, tira um print e fecha (teste de fumaça)
const CORE_DIR = app.isPackaged ? path.join(process.resourcesPath, "core") : path.join(__dirname, "..");
let core = null, win = null, quitting = false, port = 0;

// o teste usa dados próprios: roda com o app aberto e não mexe nos seus projetos
if (SMOKE) app.setPath("userData", path.join(app.getPath("temp"), "neural-smoke-data"));
else app.setPath("userData", path.join(app.getPath("appData"), "Neural UI Preview 2"));
if (!app.requestSingleInstanceLock()) app.quit(); // abrir de novo foca a janela que já existe
app.on("second-instance", () => { if (win) { if (win.isMinimized()) win.restore(); win.focus(); } });

function startCore() {
  // shortcut: usa o Python da máquina (3.10+); empacotar o core com PyInstaller quando for distribuir para leigos
  try {
    const old = readProjects();
    if (old["neural.projects"] && !old.roots) saveProjects(old);
  } catch (error) { console.error("Project migration failed", error.message); }
  const py = process.env.NEURAL_PYTHON || (process.platform === "win32" ? "python" : "python3");
  core = spawn(py, ["neural.py", "--serve", "--port", "0"], {
    cwd: CORE_DIR, windowsHide: true,
    env: { ...process.env, NEURAL_PROJECTS: projectFile(), NEURAL_HOME: app.getPath("userData"), PYTHONUNBUFFERED: "1", PYTHONIOENCODING: "utf-8" },
  });
  let buf = "";
  core.stdout.on("data", d => {
    buf += d;
    const m = buf.match(/NEURAL_PORT=(\d+)/);
    if (m && !port) { port = +m[1]; openWindow(); }
  });
  core.stderr.on("data", d => process.stderr.write(d));
  core.on("error", e => {
    dialog.showErrorBox("Neural", `Não deu para iniciar o core em Python (${e.code}).\n\n`
      + "Instale o Python 3.10 ou mais novo (python.org, marque \"Add to PATH\") e abra o Neural de novo.");
    app.quit();
  });
  core.on("exit", code => {
    if (quitting) return;
    port = 0; // caiu: sobe de novo e recarrega; as execuções interrompidas aparecem como "interrompida"
    console.error(`core saiu (${code}); reiniciando`);
    setTimeout(startCore, 1000);
  });
}

function openWindow() {
  const url = `http://127.0.0.1:${port}/`;
  if (win) return win.loadURL(url);
  const { width: sw, height: sh } = screen.getPrimaryDisplay().workAreaSize;
  win = new BrowserWindow({
    width: Math.min(1440, sw), height: Math.min(900, sh), minWidth: 960, minHeight: 600, show: false,
    backgroundColor: "#131418", title: "Neural",
    icon: app.isPackaged ? undefined : path.join(__dirname, "..", "build", "icon.png"),  // empacotado: o ícone vem do .exe
    titleBarStyle: "hidden", // a página desenha a barra; os botões do Windows continuam nativos (Snap funciona)
    titleBarOverlay: { color: "#00000000", symbolColor: "#c9cfdb", height: 52 },
    webPreferences: { preload: path.join(__dirname, "preload.js"), contextIsolation: true, sandbox: true, nodeIntegration: false,
      // o Chromium do Electron não herda o idioma do Windows: a página escolhe pt/en/es por esta lista
      additionalArguments: ["--neural-langs=" + app.getPreferredSystemLanguages().join(",")] },
  });
  win.removeMenu();
  // Nada de navegar para fora do core: links externos abrem no navegador do usuário.
  win.webContents.on("will-navigate", (e, to) => { if (to !== url) { e.preventDefault(); openExternal(to); } });
  win.webContents.setWindowOpenHandler(({ url: to }) => { openExternal(to); return { action: "deny" }; });
  win.once("ready-to-show", () => { if (!SMOKE) win.show(); });
  win.on("closed", () => { win = null; });
  win.loadURL(url);
  // NEURAL_SMOKE_JS: roda um trecho antes da captura (ex.: fechar as boas-vindas, mudar o tema) para conferir telas
  if (SMOKE && process.env.NEURAL_SMOKE_JS) win.webContents.once("did-finish-load", () =>
    setTimeout(() => win.webContents.executeJavaScript(process.env.NEURAL_SMOKE_JS).catch(e => console.log("SMOKE_JS", e.message)), 800));
  if (SMOKE) win.webContents.once("did-finish-load", () => setTimeout(async () => {
    const img = await win.webContents.capturePage();
    require("node:fs").writeFileSync(path.join(app.getPath("temp"), "neural-smoke.png"), img.toPNG());
    console.log("SMOKE_OK", path.join(app.getPath("temp"), "neural-smoke.png"));
    app.quit();
  }, +(process.env.NEURAL_SMOKE_MS || 2500)));
}

function openExternal(to) {
  if (/^https?:\/\//.test(to)) shell.openExternal(to);
}

// O core muda de porta a cada abertura. As preferências do projeto pertencem ao app.
const projectFile = () => path.join(app.getPath("userData"), "projects.json");
const picked = new Map();
function readProjects() {
  if (!fs.existsSync(projectFile())) return {};
  return JSON.parse(fs.readFileSync(projectFile(), "utf8"));
}
function trusted(event) {
  return !!win && !win.isDestroyed() && event.sender === win.webContents &&
    event.senderFrame === win.webContents.mainFrame && event.senderFrame?.url === 'http://127.0.0.1:' + port + '/';
}
function handle(channel, callback) {
  ipcMain.handle(channel, (event, ...args) => {
    if (!trusted(event)) throw Error("Untrusted window");
    return callback(event, ...args);
  });
}
handle("edit-command", (event, command) => {
  if (["undo", "redo", "cut", "copy", "paste", "selectAll"].includes(command)) event.sender[command]();
});
function projectPreferences(data) {
  if (!data || typeof data !== "object") return null;
  return Object.fromEntries(["neural.projects", "neural.cwd", "neural.welcomed"]
    .filter(key => typeof data[key] === "string").map(key => [key, data[key]]));
}
ipcMain.on("project-state", event => {
  try { event.returnValue = trusted(event) ? projectPreferences(readProjects()) : null; }
  catch { event.returnValue = null; }
});
ipcMain.on("save-projects", (event, data) => {
  try { event.returnValue = trusted(event) && saveProjects(data); }
  catch (err) { console.error("project preferences:", err.message); event.returnValue = false; }
});
function saveProjects(data) {
  const prefs = projectPreferences(data);
  if (!prefs) throw Error("invalid preferences");
  const old = readProjects(), roots = new Map(old.roots || []);
  const previous = JSON.parse(old["neural.projects"] || "[]").map(p => p.path);
  const paths = JSON.parse(prefs["neural.projects"] || "[]").map(p => p.path);
  if (prefs["neural.cwd"] && !paths.includes(prefs["neural.cwd"])) throw Error("Unknown project");
  prefs.roots = paths.map(p => {
    if (!picked.has(p) && !previous.includes(p)) throw Error("Choose the folder first");
    const root = picked.get(p) || roots.get(p);
    if (root) return [p, root];
    // Projetos antigos podem estar em discos temporariamente desconectados.
    try { return [p, fs.realpathSync.native(p)]; } catch { return [p, null]; }
  });
  fs.writeFileSync(projectFile() + ".tmp", JSON.stringify(prefs));
  fs.renameSync(projectFile() + ".tmp", projectFile());
  picked.clear();
  return true;
}
handle("connect-cli", (_event, provider) => {
  const commands = new Map([["gemini", "agy"], ["claude", "claude auth login"], ["chatgpt", "codex login"]]);
  if (process.platform !== "win32" || !commands.has(provider)) return false;
  // Login interativo do provedor em um terminal próprio, sem argumentos vindos do renderer.
  const child = spawn(process.env.ComSpec || "cmd.exe", ["/d", "/k", commands.get(provider)], {
    cwd: app.getPath("home"), detached: true, stdio: "ignore", windowsHide: false,
  });
  return new Promise(resolve => {
    child.once("error", () => resolve(false));
    child.once("spawn", () => { child.unref(); resolve(true); });
  });
});
handle("pick-folder", async event => {
  const r = await dialog.showOpenDialog(win, { properties: ["openDirectory"], title: "Escolha a pasta do projeto" });
  if (r.canceled || !trusted(event)) return null;
  const folder = r.filePaths[0];
  picked.set(folder, fs.realpathSync.native(folder));
  return folder;
});
handle("open-path", (_e, p) => {
  const root = new Map(readProjects().roots || []).get(p);
  if (!root || fs.realpathSync.native(p) !== root || !fs.statSync(p).isDirectory()) return "Unknown project";
  return shell.openPath(root);
});
handle("notify", (_e, title, body) => {
  if (Notification.isSupported() && !win?.isFocused()) new Notification({ title: String(title), body: String(body).slice(0, 200) }).show();
});

// os botões do Windows (minimizar, fechar) acompanham o tema da página
handle("theme", (_e, dark) => {
  win?.setTitleBarOverlay?.({ color: "#00000000", symbolColor: dark ? "#c9cfdb" : "#20242b", height: 52 });
});

app.whenReady().then(startCore);
app.on("window-all-closed", () => app.quit());
app.on("before-quit", () => {
  quitting = true;
  // Matar só o python deixaria os CLIs (node, agy) vivos editando arquivos: mata a árvore toda.
  if (core && core.exitCode === null) {
    if (process.platform === "win32") execFile("taskkill", ["/T", "/F", "/PID", String(core.pid)]);
    else core.kill("SIGTERM");
  }
});
