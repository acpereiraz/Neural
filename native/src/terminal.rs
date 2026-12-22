use crate::{
    i18n::t,
    theme::{accent, green, muted},
};
use eframe::egui::{self, RichText};
use neural::{
    cli::PROVIDERS,
    engine::{Result, now},
    mcp::{self, Catalog, Entry},
    store::Store,
};
use serde_json::Value;
use std::{collections::HashMap, path::Path, sync::mpsc, thread, time::Duration};

fn label(name: &str) -> &str {
    PROVIDERS
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(name, |p| p.1)
}
fn stamp(ts: f64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}
struct Editor {
    entry: Entry,
    tools: String,
    args: String,
    fixed: bool,
    http: bool,
}
impl Editor {
    fn new(entry: Entry, fixed: bool) -> Self {
        Self {
            tools: entry.tools.join(", "),
            args: serde_json::to_string(&entry.args).unwrap(),
            fixed,
            http: !entry.url.is_empty(),
            entry,
        }
    }
    fn value(&self) -> Result<Entry> {
        let mut row = self.entry.clone();
        row.tools = self
            .tools
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        if row.source.is_empty() {
            if self.http {
                row.command.clear();
                row.args.clear();
            } else {
                row.url.clear();
                row.args = serde_json::from_str(&self.args)
                    .map_err(|_| t("Os argumentos devem ser uma lista JSON de textos."))?;
            }
        }
        Ok(row)
    }
    fn draw(&mut self, ui: &mut egui::Ui) {
        let row = &mut self.entry;
        ui.strong(if self.fixed {
            t("Editar servidor")
        } else {
            t("Adicionar servidor")
        });
        if row.source.is_empty() {
            ui.label(t("Nome"));
            ui.add_enabled(
                !self.fixed,
                egui::TextEdit::singleline(&mut row.name).desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.http, false, "stdio");
                ui.selectable_value(&mut self.http, true, "HTTP");
            });
            if self.http {
                ui.label("URL");
                ui.add(egui::TextEdit::singleline(&mut row.url).desired_width(f32::INFINITY));
            } else {
                ui.label(t("Executável"));
                ui.add(egui::TextEdit::singleline(&mut row.command).desired_width(f32::INFINITY));
                ui.label(t("Argumentos em JSON"));
                ui.add(
                    egui::TextEdit::multiline(&mut self.args)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.colored_label(
                    muted(),
                    t("Os argumentos ficam em texto simples. Evite credenciais."),
                );
            }
        } else {
            ui.colored_label(accent(), row.title());
            ui.label(format!("{} · {}", row.transport, row.source));
            ui.colored_label(
                muted(),
                t("Revise a origem antes de autorizar. Alterações suspendem o vínculo."),
            );
        }
        ui.label(t("Disponível para"));
        ui.horizontal_wrapped(|ui| {
            for (key, name) in PROVIDERS {
                let mut checked = row.providers.iter().any(|p| p == key);
                if ui.checkbox(&mut checked, name).changed() {
                    row.providers.retain(|p| p != key);
                    if checked {
                        row.providers.push(key.into());
                    }
                }
            }
        });
        ui.label(t("Aprovação automática"));
        ui.add(
            egui::TextEdit::singleline(&mut self.tools)
                .desired_width(f32::INFINITY)
                .hint_text(crate::theme::hint(t("Ferramentas separadas por vírgulas"))),
        );
        ui.colored_label(
            muted(),
            t("Deixe em branco para seguir as permissões da CLI."),
        );
    }
}
struct Health {
    at: f64,
    tools: Option<Vec<String>>,
}
#[derive(Default)]
pub struct Terminal {
    catalog: Catalog,
    rows: Vec<Entry>,
    actions: Vec<Value>,
    filter: String,
    editor: Option<Editor>,
    error: String,
    health: HashMap<String, Health>,
    pending: Option<(Entry, mpsc::Receiver<Option<Vec<String>>>)>,
    confirm: Option<String>,
}
impl Terminal {
    pub fn load(&mut self, home: &Path, project: &Path, db: &Store) {
        self.error.clear();
        self.catalog = Catalog::discover(project);
        self.rows = mcp::list(home, project).unwrap_or_else(|e| {
            self.error = e.to_string();
            vec![]
        });
        self.actions = db.actions(project).unwrap_or_else(|e| {
            self.error = e.to_string();
            vec![]
        });
        self.health.retain(|name, _| {
            self.rows
                .iter()
                .any(|r| &r.name == name && r.resolve(&self.catalog).is_ok())
        });
    }
    pub fn append(&mut self, e: &Value) {
        if e["type"] == "action" {
            if self.actions.len() >= 500 {
                self.actions.remove(0);
            }
            self.actions.push(e.clone());
        }
    }
    fn save(&mut self, home: &Path, project: &Path, db: &Store, row: Entry, delete: bool) {
        match mcp::update(home, project, &row, delete) {
            Ok(()) => {
                self.editor = None;
                self.confirm = None;
                self.health.remove(&row.name);
                self.load(home, project, db);
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    fn test(&mut self, entry: Entry, project: &Path) {
        let root = project.to_owned();
        let (tx, rx) = mpsc::channel();
        self.pending = Some((entry.clone(), rx));
        thread::spawn(move || {
            let _ = tx.send(mcp::probe(&entry, &root).ok());
        });
    }
    fn servers(&mut self, ui: &mut egui::Ui, home: &Path, project: &Path, db: &Store) {
        if !self.error.is_empty() {
            ui.colored_label(crate::theme::red(), &self.error);
        }
        if let Some(editor) = &mut self.editor {
            editor.draw(ui);
            let mut save = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                save = ui.button(t("Salvar")).clicked();
                cancel = ui.button(t("Cancelar")).clicked();
            });
            if save {
                match editor.value() {
                    Ok(row) if !editor.fixed && self.rows.iter().any(|r| r.name == row.name) => {
                        self.error = t("Já existe um servidor com esse nome.").into()
                    }
                    Ok(row) => self.save(home, project, db, row, false),
                    Err(e) => self.error = e.to_string(),
                }
            } else if cancel {
                self.editor = None;
                self.error.clear();
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("+ Novo")).clicked() {
                self.editor = Some(Editor::new(Entry::default(), false));
            }
            if ui.button("Figma Desktop").clicked() {
                self.editor = Some(Editor::new(
                    Entry {
                        name: "figma".into(),
                        url: "http://127.0.0.1:3845/mcp".into(),
                        ..Default::default()
                    },
                    false,
                ));
            }
            if ui.button("+ Demo").clicked()
                && let Ok(demo) = Entry::demo()
            {
                if let Some(row) = self.rows.iter().find(|r| r.name == demo.name) {
                    self.editor = Some(Editor::new(row.clone(), true));
                } else {
                    self.save(home, project, db, demo, false);
                }
            }
        });
        ui.add_space(6.);
        ui.strong(t("Neste projeto"));
        if self.rows.is_empty() {
            ui.colored_label(muted(), t("Nenhum servidor vinculado."));
        }
        for row in self.rows.clone() {
            ui.push_id(&row.name,|ui|{
                ui.separator();
                ui.strong(row.title());
                let valid=row.resolve(&self.catalog).is_ok();
                if !valid{ui.colored_label(crate::theme::red(),t("Vínculo suspenso. Revise a origem."));}
                else if row.providers.is_empty(){ui.colored_label(muted(), t("Nenhuma IA selecionada"));}
                else{ui.colored_label(accent(),row.providers.iter().map(|s|label(s)).collect::<Vec<_>>().join("  ·  "));}
                for (p,connected) in mcp::activity(project,&row.name){
                    ui.colored_label(if connected{green()}else{muted()},format!("{} · {}",label(&p),if connected{t("MCP conectado")}else{t("Sessão configurada")}));
                }
                if let Some(h)=self.health.get(&row.name){
                    let time=stamp(h.at);
                    if let Some(tools)=&h.tools{
                        ui.colored_label(green(),format!("{} · {time} · {} {}",t("Teste OK"),tools.len(),t("ferramentas")));
                        ui.collapsing(t("Ferramentas"),|ui|for tool in tools{ui.monospace(tool);});
                    }else{ui.colored_label(crate::theme::red(),format!("{} · {time}",t("Teste falhou")));}
                }
                if self.confirm.as_ref()==Some(&row.name){
                    ui.label(t("Remover o vínculo deste projeto?"));
                    ui.horizontal(|ui|{
                        if ui.button(t("Remover")).clicked(){self.save(home,project,db,row.clone(),true);}
                        if ui.button(t("Cancelar")).clicked(){self.confirm=None;}
                    });
                }else{
                    ui.horizontal_wrapped(|ui|{
                        if self.pending.as_ref().is_some_and(|(r,_)|r==&row){ui.spinner();}
                        if ui.add_enabled(valid&&self.pending.is_none(),egui::Button::new(t("Testar"))).on_hover_text(t("Inicia o servidor e consulta as ferramentas, mesmo sem IA selecionada.")).clicked(){self.test(row.clone(),project);}
                        if ui.add_enabled(valid,egui::Button::new(t("Editar"))).clicked(){self.editor=Some(Editor::new(row.clone(),true));}
                        if ui.button(t("Excluir")).clicked(){self.confirm=Some(row.name.clone());}
                    });
                }
            });
        }
        ui.add_space(14.);
        ui.strong(t("Detectados"));
        for warning in &self.catalog.errors {
            ui.colored_label(
                crate::theme::red(),
                format!("{} {warning}", t("Falha na leitura de")),
            );
        }
        if self.catalog.entries.is_empty() {
            ui.colored_label(muted(), t("Nenhuma configuração encontrada."));
        }
        for entry in self.catalog.entries.values() {
            let saved = self.rows.iter().find(|r| r.source == entry.source);
            if saved
                .is_some_and(|r| r.fingerprint == entry.fingerprint && self.catalog.supported(r))
            {
                continue;
            }
            ui.separator();
            ui.label(&entry.label);
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(muted(), format!("{} · {}", entry.origin, entry.transport));
                if !self.catalog.supported(entry) {
                    ui.colored_label(muted(), t("Somente inventário"));
                } else if ui
                    .button(if saved.is_some() {
                        t("Revisar")
                    } else {
                        t("Vincular")
                    })
                    .clicked()
                {
                    self.editor = Some(Editor::new(entry.clone(), saved.is_some()));
                }
            });
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, home: &Path, project: &Path, db: &Store) -> bool {
        if let Some((entry, rx)) = &self.pending {
            ctx.request_repaint_after(Duration::from_millis(120));
            let result = match rx.try_recv() {
                Ok(v) => Some(v),
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
                _ => None,
            };
            if let Some(tools) = result {
                if self.rows.contains(entry) {
                    self.health
                        .insert(entry.name.clone(), Health { at: now(), tools });
                }
                self.pending = None;
            }
        }
        let mut close = false;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(8.);
            ui.horizontal(|ui| {
                ui.heading(t("Terminal e MCP"));
                ui.colored_label(
                    muted(),
                    project.file_name().unwrap_or_default().to_string_lossy(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button(t("Voltar")).clicked();
                    if ui.button(t("Atualizar")).clicked() {
                        self.load(home, project, db);
                    }
                });
            });
            ui.separator();
            egui::SidePanel::left("servers")
                .default_width(335.)
                .width_range(285.0..=430.0)
                .show_inside(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("servers-list")
                        .show(ui, |ui| self.servers(ui, home, project, db));
                });
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.filter, String::new(), t("Todas"));
                for (k, name) in PROVIDERS {
                    ui.selectable_value(&mut self.filter, k.into(), name);
                }
            });
            ui.colored_label(
                muted(),
                t("Últimas 500 ações reportadas pelas CLIs do projeto"),
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    let mut any = false;
                    for e in self
                        .actions
                        .iter()
                        .filter(|e| self.filter.is_empty() || e["warrior"] == self.filter)
                    {
                        any = true;
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(muted(), stamp(e["ts"].as_f64().unwrap_or_default()));
                            ui.colored_label(
                                accent(),
                                label(e["warrior"].as_str().unwrap_or_default()),
                            );
                            ui.strong(e["tool"].as_str().unwrap_or_default());
                        });
                        ui.label(
                            RichText::new(neural::protocol::redact(
                                e["target"].as_str().unwrap_or_default(),
                            ))
                            .monospace(),
                        );
                        ui.separator();
                    }
                    if !any {
                        ui.add_space(20.);
                        ui.colored_label(muted(), t("Nenhuma ação para exibir."));
                    }
                });
        });
        close
    }
}
