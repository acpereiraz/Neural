use crate::{
    i18n::t,
    theme::{Prefs, accent, green, hint, muted, red},
};
use eframe::egui::{self, RichText, ThemePreference};
use neural::{engine::Result, profile, runner::Runner, settings, stats, store::Store};
use serde_json::{Value, json};
use std::thread::JoinHandle;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Tab {
    #[default]
    General,
    Execution,
    Agents,
    Models,
    Skills,
    Stats,
    Data,
    Help,
}
const TABS: [(Tab, &str); 8] = [
    (Tab::General, "Geral"),
    (Tab::Execution, "Execução"),
    (Tab::Agents, "Agentes"),
    (Tab::Models, "Modelos"),
    (Tab::Skills, "Skills"),
    (Tab::Stats, "Estatísticas"),
    (Tab::Data, "Dados"),
    (Tab::Help, "Ajuda"),
];
pub fn tab(name: &str) -> Tab {
    TABS.iter()
        .find(|x| x.1 == name)
        .map_or(Tab::General, |x| x.0)
}
pub const PERMISSIONS: [(&str, &str, &str); 4] = [
    (
        "plan",
        "Planejar",
        "Os agentes leem o projeto e não alteram arquivos.",
    ),
    (
        "edits",
        "Permitir edições",
        "Os agentes poderão alterar arquivos do projeto.",
    ),
    (
        "auto",
        "Automático com proteção",
        "A CLI decide quais comandos pode executar.",
    ),
    (
        "bypass",
        "Sem restrições",
        "A CLI executa qualquer comando sem perguntar. Use apenas em pastas descartáveis.",
    ),
];
const NUMBERS: [(&str, &str, u64); 7] = [
    ("max_parallel", "Tarefas ao mesmo tempo", 1),
    ("plan_max_subtasks", "Máximo de partes por plano", 1),
    ("timeout_seconds", "Tempo máximo por agente (s)", 1),
    (
        "classify_timeout_seconds",
        "Tempo máximo da classificação (s)",
        1,
    ),
    (
        "quota_cooldown_minutes",
        "Pausa de uma IA sem saldo (min)",
        0,
    ),
    (
        "prompt_max_chars",
        "Limite de caracteres por tentativa (0 desliga)",
        0,
    ),
    (
        "graphify_max_chars",
        "Tamanho do mapa do graphify (caracteres)",
        0,
    ),
];
const SWITCHES: [(&str, &str); 3] = [
    ("triage", "Enviar pedidos simples direto ao nível 1"),
    ("cache_classification", "Reutilizar classificações"),
    ("graphify", "Usar o mapa do graphify quando existir"),
];

#[derive(Default)]
pub struct Settings {
    pub open: bool,
    pub tab: Tab,
    draft: Value,
    models: String,
    tiers: String,
    skill: (String, String),
    skills: Vec<(String, String)>,
    stats: Option<Value>,
    message: Option<Result<String>>,
    job: Option<JoinHandle<Result<String>>>,
    /// A finished import changes the conversations shown by the workspace.
    pub imported: bool,
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if crate::i18n::current() == "en" {
                ','
            } else {
                '.'
            });
        }
        out.push(c);
    }
    out
}
impl Settings {
    pub fn show_tab(&mut self, tab: Tab, runner: &Runner) {
        self.open = true;
        self.tab = tab;
        self.message = None;
        self.reload(runner);
    }
    fn reload(&mut self, runner: &Runner) {
        let engine = runner.engine();
        self.draft = (*engine.config).clone();
        let pretty = |v| serde_json::to_string_pretty(v).unwrap_or_default();
        self.models = pretty(&self.draft["strategies"]);
        self.tiers = pretty(&self.draft["tiers"]);
        self.skills = settings::skills(&engine.home);
        self.stats = Store::open(&engine.home)
            .and_then(|db| stats::stats(&db, &engine.config))
            .ok();
    }
    fn save(&mut self, runner: &Runner, changes: Value) {
        self.message = Some(settings::save(&runner.engine().home, &changes).map(|cfg| {
            runner.configure(cfg);
            t("Salvo.").into()
        }));
        if matches!(self.message, Some(Ok(_))) {
            self.reload(runner);
        }
    }
    fn start(&mut self, job: impl FnOnce() -> Result<String> + Send + 'static) {
        if self.job.is_none() {
            self.message = None;
            self.job = Some(std::thread::spawn(job));
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, runner: &Runner, prefs: &mut Prefs) {
        if let Some(job) = self.job.take_if(|j| j.is_finished()) {
            self.message = Some(
                job.join()
                    .unwrap_or_else(|_| Err(t("A operação foi interrompida.").into())),
            );
            self.imported = true;
            self.reload(runner);
        }
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new(t("Configurações"))
            .open(&mut open)
            .collapsible(false)
            .default_size([780., 540.])
            .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
            .show(ctx, |ui| {
                egui::SidePanel::left("settings-tabs")
                    .exact_width(140.)
                    .resizable(false)
                    .show_inside(ui, |ui| {
                        for (tab, name) in TABS {
                            if ui.selectable_label(self.tab == tab, t(name)).clicked() {
                                self.tab = tab;
                                self.message = None;
                            }
                        }
                    });
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(14, 4))
                    .show(ui, |ui| {
                        match &self.message {
                            Some(Ok(text)) => {
                                ui.colored_label(green(), text);
                            }
                            Some(Err(e)) => {
                                ui.colored_label(red(), e.to_string());
                            }
                            None => {}
                        }
                        if self.job.is_some() {
                            ui.spinner();
                        }
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| match self.tab {
                                Tab::General => self.general(ui, runner, prefs),
                                Tab::Execution => self.execution(ui, runner),
                                Tab::Agents => self.agents(ui, runner),
                                Tab::Models => self.orchestration(ui, runner),
                                Tab::Skills => self.team(ui, runner),
                                Tab::Stats => self.figures(ui),
                                Tab::Data => self.data(ui, runner),
                                Tab::Help => self.help(ui),
                            });
                    });
            });
        self.open = open;
    }
    fn general(&mut self, ui: &mut egui::Ui, runner: &Runner, prefs: &mut Prefs) {
        let before = prefs.clone();
        ui.strong(t("Tema"));
        ui.horizontal(|ui| {
            for (value, name) in [
                (ThemePreference::System, "Igual ao Windows"),
                (ThemePreference::Dark, "Escuro"),
                (ThemePreference::Light, "Claro"),
            ] {
                ui.selectable_value(&mut prefs.theme, value, t(name));
            }
        });
        ui.add_space(10.);
        ui.strong(t("Idioma"));
        ui.horizontal(|ui| {
            for (value, name) in [
                ("", t("Igual ao Windows")),
                ("pt", "Português"),
                ("en", "English"),
                ("es", "Español"),
            ] {
                ui.selectable_value(&mut prefs.lang, value.into(), name);
            }
        });
        if *prefs != before {
            prefs.apply(ui.ctx());
            if let Err(e) = prefs.save(&runner.engine().home) {
                self.message = Some(Err(e));
            }
        }
    }
    fn execution(&mut self, ui: &mut egui::Ui, runner: &Runner) {
        ui.strong(t("Permissão inicial das conversas"));
        for (key, name, help) in PERMISSIONS {
            if ui
                .radio(self.draft["permission"] == key, t(name))
                .on_hover_text(t(help))
                .clicked()
            {
                self.draft["permission"] = json!(key);
            }
            ui.colored_label(muted(), t(help));
        }
        ui.add_space(10.);
        ui.strong(t("Comando de verificação"));
        let mut check = text(&self.draft, "verify_cmd").to_owned();
        if ui
            .add(
                egui::TextEdit::singleline(&mut check)
                    .hint_text(hint("cargo test"))
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            self.draft["verify_cmd"] = json!(check);
        }
        ui.colored_label(muted(), t("Roda no projeto antes e depois de cada tarefa. Se um teste quebrar, a tarefa sobe de nível. Use {junit} para informar onde o comando deve gravar um relatório JUnit."));
        ui.add_space(10.);
        egui::Grid::new("numbers")
            .num_columns(2)
            .min_row_height(33.)
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 33.;
                for (key, name, min) in NUMBERS {
                    ui.label(t(name));
                    let mut n = self.draft[key].as_u64().unwrap_or(min);
                    if ui
                        .add(egui::DragValue::new(&mut n).range(min..=1_000_000))
                        .changed()
                    {
                        self.draft[key] = json!(n);
                    }
                    ui.end_row();
                }
            });
        for (key, name) in SWITCHES {
            let mut on = self.draft[key] == true;
            if ui.checkbox(&mut on, t(name)).changed() {
                self.draft[key] = json!(on);
            }
        }
        if ui.button(t("Salvar")).clicked() {
            let keys = NUMBERS
                .iter()
                .map(|n| n.0)
                .chain(SWITCHES.iter().map(|s| s.0))
                .chain(["permission", "verify_cmd"]);
            let changes: serde_json::Map<_, _> = keys
                .map(|k| (k.to_owned(), self.draft[k].clone()))
                .collect();
            self.save(runner, changes.into());
        }
    }
    fn json(&mut self, ui: &mut egui::Ui, runner: &Runner, key: &str) {
        let field = if key == "tiers" {
            &mut self.tiers
        } else {
            &mut self.models
        };
        ui.add(
            egui::TextEdit::multiline(field)
                .code_editor()
                .desired_rows(14)
                .desired_width(f32::INFINITY),
        );
        if ui.button(t("Salvar")).clicked() {
            match serde_json::from_str::<Value>(field) {
                Ok(v) => self.save(runner, json!({key:v})),
                Err(e) => self.message = Some(Err(format!("JSON: {e}").into())),
            }
        }
    }
    fn agents(&mut self, ui: &mut egui::Ui, runner: &Runner) {
        ui.strong(t("Esforço de cada agente"));
        let mut changed = false;
        egui::Grid::new("agents")
            .num_columns(3)
            .min_row_height(33.)
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 33.;
                for i in 0..9 {
                    let tier = &mut self.draft["tiers"][i / 3];
                    let provider = text(tier, "name").to_owned();
                    let agent = &mut tier["agents"][i % 3];
                    ui.colored_label(muted(), format!("{}  {provider}", i + 1));
                    ui.label(text(agent, "name"));
                    let current = text(agent, "effort").to_owned();
                    let options = [
                        ("low", "Baixo"),
                        ("medium", "Médio"),
                        ("high", "Alto"),
                        ("extra", "Máximo"),
                    ];
                    let title = options
                        .iter()
                        .find(|o| o.0 == current)
                        .map_or("—", |o| t(o.1));
                    egui::ComboBox::from_id_salt(("effort", i))
                        .selected_text(title)
                        .show_ui(ui, |ui| {
                            for (key, name) in options {
                                if ui.selectable_label(key == current, t(name)).clicked() {
                                    agent["effort"] = json!(key);
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();
                }
            });
        if changed {
            let tiers = self.draft["tiers"].clone();
            self.save(runner, json!({"tiers":tiers}));
        }
        ui.add_space(10.);
        ui.collapsing(t("Agentes e modelos (avançado)"), |ui| {
            ui.colored_label(muted(), t("Os argumentos que cada agente passa para a sua CLI. Para trocar o modelo de um nível, edite aqui."));
            self.json(ui, runner, "tiers");
        });
    }
    fn orchestration(&mut self, ui: &mut egui::Ui, runner: &Runner) {
        ui.strong(t("Modelo padrão"));
        let mut chosen = None;
        for (name, model) in self.draft["strategies"].as_object().into_iter().flatten() {
            if ui
                .radio(self.draft["strategy"] == name.as_str(), name)
                .clicked()
            {
                chosen = Some(name.clone());
            }
            ui.colored_label(muted(), text(model, "description"));
        }
        if let Some(name) = chosen {
            self.save(runner, json!({"strategy":name}));
        }
        ui.add_space(10.);
        ui.collapsing(t("Criar ou editar modelos"), |ui| {
            ui.colored_label(muted(), t("Cada etapa recebe o resultado da anterior. level vai de 1 a 9 ou \"auto\". levels roda várias IAs em paralelo. role é a instrução da etapa."));
            self.json(ui, runner, "strategies");
        });
    }
    fn team(&mut self, ui: &mut egui::Ui, runner: &Runner) {
        ui.strong(t("Instaladas"));
        ui.colored_label(
            muted(),
            t("As skills ligadas entram no pedido das três IAs e custam tokens em cada chamada."),
        );
        let active = self.draft["skills"].as_array().cloned().unwrap_or_default();
        let mut change = None;
        for (name, body) in &self.skills {
            let mut on = active.iter().any(|n| n == name);
            ui.horizontal(|ui| {
                if ui.checkbox(&mut on, name).changed() {
                    let mut list = active.clone();
                    list.retain(|n| n != name);
                    if on {
                        list.push(json!(name));
                    }
                    change = Some(list);
                }
                ui.colored_label(muted(), format!("~{} tokens", body.chars().count() / 4))
                    .on_hover_text(body.chars().take(600).collect::<String>());
            });
        }
        if let Some(list) = change {
            self.save(runner, json!({"skills":list}));
        }
        ui.separator();
        ui.strong(t("Catálogo"));
        let mut install = None;
        for item in settings::hub().as_array().into_iter().flatten() {
            let name = text(item, "name");
            ui.horizontal_wrapped(|ui| {
                ui.label(name);
                ui.colored_label(muted(), text(item, "source"));
                if self.skills.iter().any(|s| s.0 == name) {
                    ui.colored_label(green(), t("Instalada"));
                } else if ui
                    .add_enabled(self.job.is_none(), egui::Button::new(t("Instalar")))
                    .clicked()
                {
                    install = Some((name.to_owned(), text(item, "url").to_owned()));
                }
            });
            let key = match crate::i18n::current() {
                "en" => "description_en",
                "es" => "description_es",
                _ => "description",
            };
            ui.colored_label(muted(), text(item, key));
        }
        ui.separator();
        ui.strong(t("Instalar de um endereço do GitHub"));
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.skill.0)
                    .hint_text(hint(t("Nome")))
                    .desired_width(130.),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.skill.1)
                    .hint_text(hint("https://github.com/…/SKILL.md"))
                    .desired_width(300.),
            );
            if ui
                .add_enabled(self.job.is_none(), egui::Button::new(t("Instalar")))
                .clicked()
            {
                install = Some(self.skill.clone());
            }
        });
        if let Some((name, url)) = install {
            let home = runner.engine().home;
            self.start(move || {
                settings::install_skill(&home, name.trim(), url.trim())?;
                Ok(
                    t("Skill instalada e desligada. Ligue quando fizer sentido para o projeto.")
                        .into(),
                )
            });
        }
    }
    fn figures(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.stats else {
            ui.label(t("Histórico indisponível"));
            return;
        };
        let n = |v: &Value| v.as_u64().map_or("—".into(), thousands);
        let seconds = |v: &Value| {
            v.as_u64()
                .map_or("—".into(), |ms| format!("{:.1} s", ms as f64 / 1000.))
        };
        let q = &s["quality"];
        egui::Grid::new("figures")
            .num_columns(4)
            .spacing([18., 6.])
            .show(ui, |ui| {
                let rows = [
                    ("Execuções", n(&s["runs"])),
                    ("Concluídas", n(&s["ok"])),
                    ("Tentativas por execução", s["avg_attempts"].to_string()),
                    ("Execuções verificadas", n(&q["verified"])),
                    ("Tokens", n(&s["tokens_total"])),
                    ("Tokens do orquestrador", n(&s["tokens_orchestrator"])),
                    ("Tokens em cache", n(&s["tokens_cache"])),
                    ("Tokens economizados", n(&s["saved"]["tokens"])),
                    (
                        "Tokens por execução verificada",
                        n(&q["tokens_per_verified"]),
                    ),
                    ("Regressões detectadas", n(&q["regressions"])),
                    ("Duração mediana", seconds(&q["p50_ms"])),
                    ("Duração p95", seconds(&q["p95_ms"])),
                ];
                for (i, (name, value)) in rows.into_iter().enumerate() {
                    ui.colored_label(muted(), t(name));
                    ui.strong(value);
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        ui.separator();
        egui::Grid::new("providers")
            .num_columns(5)
            .spacing([18., 6.])
            .show(ui, |ui| {
                for name in ["IA", "Chamadas", "Sucesso", "Tempo médio", "Tokens"] {
                    ui.colored_label(muted(), t(name));
                }
                ui.end_row();
                for (key, label) in neural::cli::PROVIDERS {
                    let p = &s["warriors"][key];
                    let calls = p["calls"].as_u64().unwrap_or(0);
                    ui.label(label);
                    ui.label(calls.to_string());
                    let rate = (p["ok"].as_u64().unwrap_or(0) * 100).checked_div(calls);
                    ui.label(rate.map_or("—".into(), |n| format!("{n}%")));
                    ui.label(seconds(&p["avg_ms"]));
                    ui.label(n(&p["tokens"]));
                    ui.end_row();
                }
            });
        let bars = |ui: &mut egui::Ui, title: &'static str, rows: &Value| {
            let Some(rows) = rows.as_object().filter(|r| !r.is_empty()) else {
                return;
            };
            ui.add_space(10.);
            ui.strong(t(title));
            let top = rows
                .values()
                .filter_map(Value::as_u64)
                .max()
                .unwrap_or(0)
                .max(1);
            for (name, value) in rows {
                let value = value.as_u64().unwrap_or(0);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [90., 16.],
                        egui::Label::new(RichText::new(name).color(muted())),
                    );
                    ui.add(
                        egui::ProgressBar::new(value as f32 / top as f32)
                            .desired_width(260.)
                            .fill(accent())
                            .desired_height(10.),
                    );
                    ui.label(thousands(value));
                });
            }
        };
        bars(ui, "Tarefas por nível", &s["levels"]);
        bars(ui, "Tokens por dia", &s["days"]);
    }
    fn data(&mut self, ui: &mut egui::Ui, runner: &Runner) {
        let home = runner.engine().home;
        let idle = self.job.is_none();
        ui.strong(t("Histórico da versão anterior"));
        ui.colored_label(muted(), t("Traz conversas, anexos e revisões. O perfil de origem é apenas lido e a importação pode ser repetida."));
        let mut source = None;
        for path in profile::legacy() {
            if ui
                .add_enabled(idle, egui::Button::new(path.display().to_string()))
                .clicked()
            {
                source = Some(path);
            }
        }
        if ui
            .add_enabled(idle, egui::Button::new(t("Escolher outra pasta…")))
            .clicked()
        {
            source = rfd::FileDialog::new().pick_folder();
        }
        if let Some(source) = source {
            let home = home.clone();
            self.start(move || {
                let n = profile::import(&source, &home)?;
                Ok(t("{n} conversas importadas.").replace("{n}", &n.to_string()))
            });
        }
        ui.separator();
        ui.strong(t("Cópia de segurança"));
        ui.colored_label(muted(), t("Cria uma pasta com o histórico, os anexos e as configurações. Conclua as tarefas em execução antes."));
        if ui
            .add_enabled(idle, egui::Button::new(t("Exportar…")))
            .clicked()
            && let Some(folder) = rfd::FileDialog::new().pick_folder()
        {
            let target = folder.join(format!(
                "neural-{}",
                chrono::Local::now().format("%Y-%m-%d-%H%M%S")
            ));
            self.start(move || {
                profile::export(&home, &target)?;
                Ok(target.display().to_string())
            });
        }
        ui.colored_label(
            muted(),
            t("Para restaurar uma cópia, use neural-cli --restore CÓPIA PASTA-NOVA."),
        );
    }
    fn help(&self, ui: &mut egui::Ui) {
        ui.strong(t("Atalhos"));
        egui::Grid::new("keys").num_columns(2).show(ui, |ui| {
            for (key, name) in [
                ("Ctrl+Enter", "Enviar"),
                ("Ctrl+N", "Nova conversa"),
                ("Ctrl+K", "Comandos e conversas"),
                ("Ctrl+B", "Brain"),
                ("Ctrl+O", "Escolher projeto…"),
                ("Ctrl+,", "Configurações"),
                ("Esc", "Fechar ou voltar"),
            ] {
                ui.monospace(key);
                ui.label(t(name));
                ui.end_row();
            }
        });
        ui.add_space(10.);
        ui.strong(t("Níveis"));
        ui.colored_label(muted(), t("O orquestrador dá uma nota de 1 a 9 para a tarefa. Se um agente não resolver, a tarefa sobe para o próximo com o motivo da falha."));
        for i in 0..9 {
            let tier = &self.draft["tiers"][i / 3];
            ui.label(format!(
                "{}   {} · {}",
                i + 1,
                text(tier, "name"),
                text(&tier["agents"][i % 3], "name")
            ));
        }
    }
}
