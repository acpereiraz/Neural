// Ponte estreita entre a página e o sistema: só estas funções, nada de Node na página.
const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("neural", {
  app: true,
  pickFolder: () => ipcRenderer.invoke("pick-folder"),
  openPath: p => ipcRenderer.invoke("open-path", p),
  notify: (title, body) => ipcRenderer.invoke("notify", title, body),
});
