// Ponte estreita entre a página e o sistema: só estas funções, nada de Node na página.
const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("neural", {
  app: true,
  edit: command => ipcRenderer.invoke("edit-command", command),
  langs: ((process.argv.find(a => a.startsWith("--neural-langs=")) || "").split("=")[1] || "").split(",").filter(Boolean),
  projectState: () => ipcRenderer.sendSync("project-state"),
  saveProjects: data => ipcRenderer.sendSync("save-projects", data),
  connect: provider => ipcRenderer.invoke("connect-cli", provider),
  pickFolder: () => ipcRenderer.invoke("pick-folder"),
  openPath: p => ipcRenderer.invoke("open-path", p),
  notify: (title, body) => ipcRenderer.invoke("notify", title, body),
  theme: dark => ipcRenderer.invoke("theme", !!dark),
});
