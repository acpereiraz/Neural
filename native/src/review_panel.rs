use crate::{
    i18n::t,
    theme::{accent, green, muted},
};
use eframe::egui::{self, RichText};
use neural::{
    engine::Result,
    review::{Revision, Shadow},
    store::Store,
};
use serde_json::Value;
use std::{path::PathBuf, thread, time::Duration};

#[derive(Clone, Copy)]
enum Operation {
    Show,
    Keep,
    Undo,
}
enum Response {
    Diff(String),
    Event(Value),
}

pub struct ReviewPanel {
    pub run: String,
    root: PathBuf,
    profile: PathBuf,
    revision: Revision,
    selected: usize,
    diff: String,
    error: String,
    confirm: bool,
    pending: Option<thread::JoinHandle<Result<Response>>>,
}
impl ReviewPanel {
    pub fn open(event: &Value, root: PathBuf, profile: PathBuf) -> Result<Self> {
        let revision: Revision = serde_json::from_value(event.clone())?;
        if revision.files.is_empty() {
            return Err(t("Não há arquivos alterados").into());
        }
        let mut panel = Self {
            run: event["run"].as_str().ok_or("Execução ausente")?.into(),
            root,
            profile,
            revision,
            selected: 0,
            diff: String::new(),
            error: String::new(),
            confirm: false,
            pending: None,
        };
        panel.start(Operation::Show);
        Ok(panel)
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    fn start(&mut self, op: Operation) {
        if self.busy() {
            return;
        }
        self.error.clear();
        self.confirm = false;
        if matches!(op, Operation::Show) {
            self.diff.clear();
        }
        let (profile, folder, id, rev, index) = (
            self.profile.clone(),
            self.root.clone(),
            self.run.clone(),
            self.revision.clone(),
            self.selected,
        );
        self.pending = Some(thread::spawn(move || {
            let shadow = Shadow::new(&profile, &folder)?;
            if matches!(op, Operation::Show) {
                return Ok(Response::Diff(shadow.diff(&rev, index, 1)?));
            }
            let mut db = Store::open(&profile)?;
            let e = if matches!(op, Operation::Keep) {
                shadow.keep(&mut db, &id, &rev.after)?
            } else {
                shadow.undo(&mut db, &id, &rev.after)?
            };
            Ok(Response::Event(e))
        }));
    }
    pub fn poll(&mut self, ctx: &egui::Context, events: &mut Vec<Value>) {
        if let Some(job) = &self.pending {
            if !job.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            match self.pending.take().unwrap().join() {
                Ok(Ok(Response::Diff(text))) => self.diff = text,
                Ok(Ok(Response::Event(event))) => events.push(event),
                Ok(Err(e)) => self.error = e.to_string(),
                Err(_) => self.error = t("A revisão foi interrompida.").into(),
            }
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, events: &mut Vec<Value>, running: bool) -> bool {
        self.poll(ctx, events);
        let mut close = false;
        let done = events
            .iter()
            .rev()
            .find(|e| e["run"] == self.run && e["type"] == "undone");
        let reviewed = events.iter().any(|e| {
            e["run"] == self.run && e["type"] == "reviewed" && e["after"] == self.revision.after
        });
        let idle = !self.busy() && !running;
        egui::SidePanel::right("review").default_width(430.).width_range(300.0..=780.0).show(ctx,|ui|{
            ui.horizontal(|ui|{
                ui.heading(t("Revisão"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    close=ui.add_enabled(!self.busy(),egui::Button::new(t("Fechar")).frame(false)).clicked();
                    if self.busy(){ui.spinner();}
                });
            });
            ui.separator();
            let files=&self.revision.files;
            ui.colored_label(muted(),format!("{} ({})",t("Arquivos alterados"),files.len()));
            let mut picked=None;
            egui::ScrollArea::vertical().id_salt("files").max_height(170.).show_rows(ui,24.,files.len(),|ui,range|{
                for i in range{
                    let file=&files[i];
                    let stats=match (file.add,file.del){(Some(a),Some(d))=>format!("+{a}  −{d}"),_=>t("Binário").into()};
                    ui.horizontal(|ui|{
                        ui.label(RichText::new(stats).monospace().color(muted()));
                        if ui.add_enabled(!self.busy(),egui::SelectableLabel::new(i==self.selected,&file.path)).on_hover_text(&file.path).clicked(){picked=Some(i);}
                    });
                }
            });
            if let Some(index)=picked{
                self.selected=index;
                self.start(Operation::Show);
            }
            ui.separator();
            if !self.error.is_empty(){ui.colored_label(crate::theme::red(),&self.error);}
            if let Some(event)=done{
                let count=|key:&str|event[key].as_array().map_or(0,Vec::len);
                ui.colored_label(accent(),format!("{}: {}   {}: {}",t("Restaurados"),count("restored"),t("Preservados"),count("kept")));
                for path in event["kept"].as_array().into_iter().flatten(){ui.label(path.as_str().unwrap_or(""));}
                for err in event["errors"].as_array().into_iter().flatten(){ui.colored_label(crate::theme::red(),err.as_str().unwrap_or(""));}
            }else if self.confirm{
                ui.label(t("Desfazer todos os arquivos desta execução? Arquivos editados depois serão preservados."));
                ui.horizontal(|ui|{
                    if ui.add_enabled(idle,egui::Button::new(t("Confirmar desfazer"))).clicked(){self.start(Operation::Undo);}
                    if ui.button(t("Cancelar")).clicked(){self.confirm=false;}
                });
            }else{
                ui.horizontal(|ui|{
                    if ui.add_enabled(idle&&!reviewed,egui::Button::new(if reviewed{t("Mantidas")}else{t("Manter alterações")})).clicked(){self.start(Operation::Keep);}
                    if ui.add_enabled(idle,egui::Button::new(t("Desfazer…"))).clicked(){self.confirm=true;}
                });
            }
            ui.separator();
            ui.label(RichText::new(&self.revision.files[self.selected].path).strong());
            let lines:Vec<_>=self.diff.lines().collect();
            egui::ScrollArea::both().id_salt((&self.run,self.selected)).auto_shrink([false,false]).show_rows(ui,16.,lines.len(),|ui,range|{
                for line in &lines[range]{
                    let color=if line.starts_with('+'){green()}else if line.starts_with('-'){crate::theme::red()}else if line.starts_with("@@"){accent()}else{muted()};
                    ui.add(egui::Label::new(RichText::new(*line).monospace().size(13.).color(color)).extend().selectable(true));
                }
            });
        });
        close
    }
}
