use crate::backend::{self, CopyStatus, Repo, Settings, Target};
use crate::recipe::{self, Recipe, Running};
use crate::updates::{self, AvailableUpdate, Channel};
use eframe::egui::{
    self, Align, Button, Color32, Context, Frame, Layout, Margin, RichText, ScrollArea, TextEdit,
    Ui, Visuals,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc, thread, time::Duration};

const ACCENT: Color32 = Color32::from_rgb(121, 237, 193);
const MUTED: Color32 = Color32::from_rgb(158, 174, 195);
const PANEL: Color32 = Color32::from_rgb(24, 34, 49);

enum Done {
    Catalog(backend::Account, Vec<Repo>),
    Linked(u64, PathBuf, String),
    Updated(String),
    Targets(u64, Vec<Target>),
    Built(u64, PathBuf, Option<String>, String),
    RequirementsChecked(u64, String, backend::Result<String>),
    RecipeStarted(u64, Running, String),
    RecipeStopped(u64, Running, backend::Result<()>),
    UpdateChecked(backend::Result<Option<AvailableUpdate>>),
    Message(String),
}

enum UpdateCheck {
    Idle,
    Checking,
    Complete(backend::Result<Option<AvailableUpdate>>),
}

struct RepoDetails {
    readme: backend::Result<Option<backend::Readme>>,
    #[cfg(windows)]
    web_document: Option<String>,
    sync: Option<backend::Result<CopyStatus>>,
    revision: Option<String>,
    documentation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Clone,
    Update,
    Run,
    Build,
    Configure,
    Detect,
    Recipe,
    CheckRequirements,
    Open,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Clone => "Clonar",
            Self::Update => "Actualizar",
            Self::Run => "Ejecutar",
            Self::Build => "Compilar",
            Self::Configure => "Configurar",
            Self::Detect => "Detectar binarios",
            Self::Recipe => "Ejecutar",
            Self::CheckRequirements => "Comprobar requisitos",
            Self::Open => "Abrir en navegador",
        }
    }
}

fn primary_action(
    local: bool,
    sync: Option<CopyStatus>,
    executable: bool,
    cargo: bool,
    stale: bool,
) -> Action {
    if !local {
        Action::Clone
    } else if sync == Some(CopyStatus::Update) {
        Action::Update
    } else if executable && !stale {
        Action::Run
    } else if cargo {
        Action::Build
    } else {
        Action::Configure
    }
}

#[derive(PartialEq)]
enum Filter {
    All,
    Local,
    Private,
    Public,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RepoSettingsPage {
    Local,
    Requirements,
    Launch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    General,
    Updates,
}

impl RepoSettingsPage {
    fn title(self) -> &'static str {
        match self {
            Self::Local => "Copia local",
            Self::Requirements => "Requisitos",
            Self::Launch => "Compilación y ejecución",
        }
    }
}

struct RequirementsReport {
    recipe_source: String,
    result: backend::Result<String>,
}

pub struct App {
    settings: Settings,
    file: PathBuf,
    selected: Option<u64>,
    search: String,
    filter: Filter,
    worker: Option<mpsc::Receiver<backend::Result<Done>>>,
    busy: String,
    status: String,
    error: bool,
    show_settings: bool,
    settings_page: SettingsPage,
    settings_error: Option<String>,
    settings_library: String,
    settings_cargo: String,
    update_check: UpdateCheck,
    show_log: bool,
    folder_input: String,
    release: bool,
    confirmed_account: bool,
    repo_details: Option<RepoDetails>,
    details_worker: Option<mpsc::Receiver<RepoDetails>>,
    readme_cache: CommonMarkCache,
    #[cfg(windows)]
    readme_reader: crate::readme_web::Reader,
    #[cfg(windows)]
    readme_area: Option<egui::Rect>,
    #[cfg(windows)]
    readme_dialogs: Vec<egui::Rect>,
    repo_settings_page: Option<RepoSettingsPage>,
    requirements_reports: BTreeMap<u64, RequirementsReport>,
    running: BTreeMap<u64, Running>,
    approval: Option<(Action, Repo, PathBuf, Recipe)>,
    outgoing_url: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(15, 23, 35);
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = Color32::from_rgb(9, 16, 27);
        visuals.selection.bg_fill = Color32::from_rgb(41, 83, 78);
        visuals.hyperlink_color = ACCENT;
        cc.egui_ctx.set_visuals(visuals);
        cc.egui_ctx
            .style_mut(|style| style.spacing.item_spacing = egui::vec2(10.0, 9.0));

        let file = backend::state_path();
        let loaded = Settings::load(&file);
        let status = loaded
            .as_ref()
            .err()
            .map(|err| format!("No se pudo leer la biblioteca. {err}"));
        let settings = loaded.unwrap_or_default();
        let mut app = Self {
            selected: settings.repos.first().map(|repo| repo.id),
            settings,
            file,
            search: String::new(),
            filter: Filter::All,
            worker: None,
            busy: String::new(),
            status: status.unwrap_or_default(),
            error: false,
            show_settings: false,
            settings_page: SettingsPage::General,
            settings_error: None,
            settings_library: String::new(),
            settings_cargo: String::new(),
            update_check: UpdateCheck::Idle,
            show_log: false,
            folder_input: String::new(),
            release: true,
            confirmed_account: false,
            repo_details: None,
            details_worker: None,
            readme_cache: CommonMarkCache::default(),
            #[cfg(windows)]
            readme_reader: crate::readme_web::Reader::default(),
            #[cfg(windows)]
            readme_area: None,
            #[cfg(windows)]
            readme_dialogs: Vec::new(),
            repo_settings_page: None,
            requirements_reports: BTreeMap::new(),
            running: BTreeMap::new(),
            approval: None,
            outgoing_url: None,
        };
        app.refresh(&cc.egui_ctx);
        app
    }

    fn start(
        &mut self,
        ctx: &Context,
        label: &str,
        work: impl FnOnce() -> backend::Result<Done> + Send + 'static,
    ) {
        if self.worker.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        self.worker = Some(receiver);
        self.busy = label.into();
        self.error = false;
        thread::spawn(move || {
            let _ = sender.send(work());
            ctx.request_repaint();
        });
    }

    fn refresh(&mut self, ctx: &Context) {
        self.start(ctx, "Consultando GitHub", || {
            backend::catalog().map(|(account, repos)| Done::Catalog(account, repos))
        });
    }

    fn reload_detail(&mut self) {
        self.repo_details = None;
        self.details_worker = None;
        self.readme_cache = CommonMarkCache::default();
    }

    fn load_detail(&mut self, ctx: &Context, repo: &Repo, folder: &std::path::Path, local: bool) {
        if self.repo_details.is_some()
            || self.details_worker.is_some()
            || (self.worker.is_some() && !self.confirmed_account)
        {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let (ctx, repo, folder) = (ctx.clone(), repo.clone(), folder.to_owned());
        let signed_in = self.confirmed_account;
        self.details_worker = Some(receiver);
        thread::spawn(move || {
            let readme = backend::readme(&repo, &folder, signed_in);
            #[cfg(windows)]
            let web_document = match &readme {
                Ok(Some(readme)) if !readme.local => backend::github_readme_html(&repo)
                    .ok()
                    .and_then(|html| crate::readme_web::document(&repo, &html)),
                _ => None,
            };
            let revision = local.then(|| backend::revision(&folder).ok()).flatten();
            let documentation =
                local && Recipe::load(&folder).is_ok_and(|recipe| !recipe.is_runnable());
            let sync = (local && signed_in).then(|| backend::copy_status(&repo, &folder));
            let _ = sender.send(RepoDetails {
                readme,
                #[cfg(windows)]
                web_document,
                sync,
                revision,
                documentation,
            });
            ctx.request_repaint();
        });
    }

    fn save(&mut self) {
        if let Err(err) = self.settings.save(&self.file) {
            self.status = format!("No se pudo guardar la biblioteca. {err}");
            self.error = true;
            self.show_log = true;
        }
    }

    fn complete(&mut self, result: backend::Result<Done>) {
        match result {
            Err(err) => {
                if matches!(self.update_check, UpdateCheck::Checking) {
                    self.update_check = UpdateCheck::Complete(Err(err.clone()));
                }
                self.status = err;
                self.error = true;
                self.show_log = true;
            }
            Ok(Done::Catalog(account, repos)) => {
                self.confirmed_account = true;
                self.settings.account = account.login;
                self.settings.repos = repos;
                if !self
                    .settings
                    .repos
                    .iter()
                    .any(|repo| Some(repo.id) == self.selected)
                {
                    self.selected = self.settings.repos.first().map(|repo| repo.id);
                    self.folder_input.clear();
                }
                self.status = format!(
                    "Catálogo sincronizado · {} repositorios",
                    self.settings.repos.len()
                );
                self.reload_detail();
                self.save();
            }
            Ok(Done::Linked(id, folder, message)) => {
                self.settings.local.entry(id).or_default().folder =
                    folder.to_string_lossy().into_owned();
                self.folder_input.clear();
                self.status = message;
                self.reload_detail();
                self.save();
            }
            Ok(Done::Updated(message)) => {
                self.status = message;
                self.reload_detail();
            }
            Ok(Done::Targets(id, targets)) => {
                let local = self.settings.local.entry(id).or_default();
                let previous = local.targets.get(local.selected).map(Target::label);
                local.selected = targets
                    .iter()
                    .position(|target| Some(target.label()) == previous)
                    .unwrap_or_default();
                self.status = if targets.is_empty() {
                    "Cargo no encontró ejecutables en este manifiesto.".into()
                } else {
                    format!(
                        "{} ejecutables detectados. Selecciona el que quieras compilar.",
                        targets.len()
                    )
                };
                local.targets = targets;
                self.save();
            }
            Ok(Done::Built(id, path, revision, detail)) => {
                let local = self.settings.local.entry(id).or_default();
                local.executable = path.to_string_lossy().into_owned();
                local.built_revision = revision;
                self.status = format!("Compilación lista\n{}\n{}", path.display(), detail.trim());
                self.save();
            }
            Ok(Done::RequirementsChecked(id, recipe_source, result)) => {
                self.status = match &result {
                    Ok(_) => "Requisitos comprobados.".into(),
                    Err(_) => "Hay comprobaciones de requisitos que fallaron.".into(),
                };
                self.error = result.is_err();
                self.requirements_reports.insert(
                    id,
                    RequirementsReport {
                        recipe_source,
                        result,
                    },
                );
            }
            Ok(Done::RecipeStarted(id, running, key)) => {
                self.outgoing_url = running.url.clone();
                self.status = format!("Proyecto iniciado\n{}", recipe::log_tail(&running.log));
                self.settings.local.entry(id).or_default().prepared_recipe = Some(key);
                self.running.insert(id, running);
                self.save();
            }
            Ok(Done::RecipeStopped(id, running, result)) => match result {
                Ok(()) => self.status = "Proyecto detenido.".into(),
                Err(err) => {
                    self.running.insert(id, running);
                    self.complete(Err(err));
                }
            },
            Ok(Done::UpdateChecked(result)) => {
                self.status = match &result {
                    Ok(Some(update)) => format!("Gitstore {} disponible.", update.version),
                    Ok(None) => "Gitstore está al día para este canal.".into(),
                    Err(err) => err.clone(),
                };
                self.error = result.is_err();
                self.update_check = UpdateCheck::Complete(result);
            }
            Ok(Done::Message(message)) => self.status = message,
        }
    }

    fn poll(&mut self) {
        if let Some(receiver) = &self.worker {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("La operación terminó sin respuesta.".into()))
                }
            };
            if let Some(result) = result {
                self.worker = None;
                self.complete(result);
            }
        }
        if let Some(receiver) = &self.details_worker {
            match receiver.try_recv() {
                Ok(details) => {
                    self.repo_details = Some(details);
                    self.details_worker = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.repo_details = Some(RepoDetails {
                        readme: Err("La consulta del repositorio terminó sin respuesta.".into()),
                        #[cfg(windows)]
                        web_document: None,
                        sync: None,
                        revision: None,
                        documentation: false,
                    });
                    self.details_worker = None;
                }
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, ctx: &Context) {
        Frame::new().fill(PANEL).inner_margin(Margin::symmetric(22, 13)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Gitstore").size(25.0).strong().color(ACCENT));
                ui.label(RichText::new("Biblioteca de GitHub").size(15.0).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Configuración").clicked() {
                        self.show_settings = true;
                        self.settings_error = None;
                        self.settings_library = self.settings.library.clone();
                        self.settings_cargo = self.settings.cargo.clone();
                    }
                    let idle = self.worker.is_none();
                    let account = if self.settings.account.is_empty() { "Iniciar sesión" } else { "Cambiar sesión" };
                    if ui.add_enabled(idle, Button::new(account)).clicked() {
                        self.confirmed_account = false;
                        self.start(ctx, "Completa el inicio de sesión de GitHub en la ventana de GitHub CLI", || {
                            backend::login()?;
                            backend::catalog().map(|(account, repos)| Done::Catalog(account, repos))
                        });
                    }
                    if ui.add_enabled(idle, Button::new("Sincronizar")).clicked() {
                        self.refresh(ctx);
                    }
                    if !self.settings.account.is_empty() {
                        let account = format!("@{}", self.settings.account);
                        ui.label(RichText::new(account).color(if self.confirmed_account { ACCENT } else { MUTED }))
                            .on_hover_text(if self.confirmed_account { "Sesión confirmada" } else { "Catálogo local guardado" });
                    }
                });
            });
        });
    }

    fn update_settings(&mut self, ui: &mut Ui, ctx: &Context) {
        ui.label(format!("Versión instalada · {}", updates::CURRENT_VERSION));
        let mut channel = self.settings.update_channel;
        let checking = matches!(self.update_check, UpdateCheck::Checking);
        ui.add_enabled_ui(!checking, |ui| {
            ui.horizontal(|ui| {
                ui.label("Canal");
                ui.selectable_value(&mut channel, Channel::Stable, "Estable");
                ui.selectable_value(&mut channel, Channel::Beta, "Beta");
            });
        });
        if channel != self.settings.update_channel {
            self.settings.update_channel = channel;
            self.update_check = UpdateCheck::Idle;
            self.save();
        }
        ui.weak(match channel {
            Channel::Stable => "Recibe versiones finales.",
            Channel::Beta => "Recibe versiones de prueba y versiones finales.",
        });
        if ui
            .add_enabled(self.worker.is_none(), Button::new("Buscar actualizaciones"))
            .clicked()
        {
            self.update_check = UpdateCheck::Checking;
            self.start(ctx, "Buscando actualizaciones de Gitstore", move || {
                Ok(Done::UpdateChecked(updates::check(channel)))
            });
        }
        match &self.update_check {
            UpdateCheck::Idle => {}
            UpdateCheck::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Consultando GitHub Releases…");
                });
            }
            UpdateCheck::Complete(Ok(None)) => {
                ui.label("No hay una versión superior en este canal.");
            }
            UpdateCheck::Complete(Ok(Some(update))) => {
                ui.strong(format!("Versión {} disponible", update.version));
                ui.horizontal(|ui| {
                    if ui.button("Descargar actualización").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&update.installer_url));
                    }
                    ui.hyperlink_to("Notas de la versión", &update.release_url);
                });
                if cfg!(windows) {
                    ui.weak("Cierra Gitstore antes de abrir el instalador descargado.");
                } else {
                    ui.weak("Cierra Gitstore e instala el paquete desde la carpeta de descargas.");
                    ui.monospace(format!("sudo apt install ./{}", update.installer_name));
                }
            }
            UpdateCheck::Complete(Err(err)) => {
                ui.colored_label(Color32::LIGHT_RED, err);
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.heading("Repositorios");
        ui.add(
            TextEdit::singleline(&mut self.search)
                .hint_text("Buscar por nombre, lenguaje o topic")
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.filter, Filter::All, "Todos");
            ui.selectable_value(&mut self.filter, Filter::Local, "Locales");
            ui.selectable_value(&mut self.filter, Filter::Private, "Privados");
            ui.selectable_value(&mut self.filter, Filter::Public, "Públicos");
        });
        ui.separator();
        let search = self.search.trim().to_lowercase();
        let mut count = 0;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for repo in &self.settings.repos {
                    let folder = self.settings.folder(repo);
                    let local = folder.is_absolute() && folder.join(".git").exists();
                    let include = match self.filter {
                        Filter::All => true,
                        Filter::Local => local,
                        Filter::Private => repo.private,
                        Filter::Public => !repo.private,
                    };
                    let matches = search.is_empty()
                        || repo.name.to_lowercase().contains(&search)
                        || repo
                            .description
                            .as_deref()
                            .is_some_and(|value| value.to_lowercase().contains(&search))
                        || repo
                            .language
                            .as_deref()
                            .is_some_and(|value| value.to_lowercase().contains(&search))
                        || repo
                            .topics
                            .iter()
                            .any(|topic| topic.to_lowercase().contains(&search));
                    if !include || !matches {
                        continue;
                    }
                    count += 1;
                    let title = format!(
                        "{}\n{}  ·  {}",
                        repo.name,
                        if local { "Local" } else { "GitHub" },
                        if repo.private { "Privado" } else { "Público" }
                    );
                    let button = Button::new(RichText::new(title).size(14.0))
                        .selected(self.selected == Some(repo.id))
                        .min_size(egui::vec2(ui.available_width(), 48.0));
                    if ui.add(button).clicked() && self.selected != Some(repo.id) {
                        self.selected = Some(repo.id);
                        self.folder_input.clear();
                        self.repo_details = None;
                        self.details_worker = None;
                        self.readme_cache = CommonMarkCache::default();
                    }
                }
                if count == 0 && !self.settings.repos.is_empty() {
                    ui.weak("No hay repositorios con esos filtros.");
                }
            });
    }

    fn detail(&mut self, ui: &mut Ui, ctx: &Context, repo: Repo) {
        let folder = self.settings.folder(&repo);
        let installed = folder.is_absolute() && folder.join(".git").exists();
        self.load_detail(ctx, &repo, &folder, installed);
        let settings = self
            .settings
            .local
            .get(&repo.id)
            .cloned()
            .unwrap_or_default();
        let sync = self
            .repo_details
            .as_ref()
            .and_then(|details| details.sync.as_ref());
        let state = sync.and_then(|status| status.as_ref().ok()).copied();
        let sync_error = sync.and_then(|status| status.as_ref().err()).cloned();
        let revision = self
            .repo_details
            .as_ref()
            .and_then(|details| details.revision.as_ref());
        let stale = settings
            .built_revision
            .as_ref()
            .zip(revision)
            .is_some_and(|(built, head)| built != head);
        let executable = !settings.executable.trim().is_empty()
            && folder.join(settings.executable.trim()).is_file();
        let manifest = if settings.manifest.trim().is_empty() {
            "Cargo.toml"
        } else {
            settings.manifest.trim()
        };
        let action = primary_action(
            installed,
            state,
            executable,
            folder.join(manifest).is_file(),
            stale,
        );
        let has_recipe = installed && folder.join(recipe::NAME).is_file();
        let documentation = self
            .repo_details
            .as_ref()
            .is_some_and(|details| details.documentation);
        let running = self.running.get(&repo.id);
        let is_running = running.is_some();
        let can_open = running.is_some_and(|run| run.url.is_some());
        let action = if can_open {
            Action::Open
        } else if has_recipe && action != Action::Update {
            if documentation {
                Action::Configure
            } else {
                Action::Recipe
            }
        } else {
            action
        };

        Frame::new()
            .inner_margin(Margin::symmetric(20, 10))
            .show(ui, |ui| {
                ui.label(RichText::new(repo.owner.login.as_str()).color(MUTED));
                ui.label(RichText::new(&repo.name).size(31.0).strong());
                if let Some(description) = &repo.description {
                    ui.label(description);
                }
                ui.horizontal_wrapped(|ui| {
                    for value in [
                        Some(if repo.private { "Privado" } else { "Público" }),
                        repo.language.as_deref(),
                        Some(repo.default_branch.as_str()),
                        repo.archived.then_some("Archivado"),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        ui.label(RichText::new(value).color(MUTED));
                    }
                    ui.hyperlink_to("Abrir en GitHub", repo.url());
                });
                if !repo.topics.is_empty() {
                    ui.label(RichText::new(repo.topics.join("  ·  ")).color(MUTED));
                }
            });

        let status = if is_running {
            "En ejecución"
        } else if !installed {
            "Sin copia local"
        } else if documentation && state != Some(CopyStatus::Update) {
            "Documentación"
        } else {
            match state {
                Some(CopyStatus::Current) if stale => "Compilación anterior a la revisión actual",
                Some(CopyStatus::Current) => "Al día",
                Some(CopyStatus::Update) => "Actualización disponible",
                Some(CopyStatus::Dirty) => "Cambios locales",
                Some(CopyStatus::OtherBranch) => "En otra rama",
                None if self.repo_details.is_none() => "Comprobando versión…",
                None => "Copia local",
            }
        };
        let enabled = self.worker.is_none()
            && (!is_running || can_open)
            && (!matches!(action, Action::Clone | Action::Update) || self.confirmed_account);

        Frame::new()
            .fill(PANEL)
            .inner_margin(Margin::symmetric(20, 10))
            .corner_radius(6)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let primary = Button::new(
                        RichText::new(action.label())
                            .size(16.0)
                            .strong()
                            .color(Color32::from_rgb(11, 39, 32)),
                    )
                    .fill(ACCENT)
                    .min_size(egui::vec2(136.0, 37.0))
                    .corner_radius(5);
                    if (!documentation || action == Action::Update)
                        && ui.add_enabled(enabled, primary).clicked()
                    {
                        self.perform(ctx, action, repo.clone(), folder.clone());
                    }
                    if is_running
                        && ui
                            .add_enabled(self.worker.is_none(), Button::new("Detener"))
                            .clicked()
                        && let Some(mut running) = self.running.remove(&repo.id)
                    {
                        let id = repo.id;
                        self.start(ctx, "Deteniendo el proyecto", move || {
                            let result = running.stop();
                            Ok(Done::RecipeStopped(id, running, result))
                        });
                    }
                    let status_width = (ui.available_width() - 118.0).max(0.0);
                    let indicator = ui
                        .allocate_ui_with_layout(
                            egui::vec2(status_width, 26.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(status).color(MUTED)).truncate(),
                                )
                            },
                        )
                        .inner;
                    if let Some(err) = &sync_error {
                        indicator.on_hover_text(err);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new("Ajustes").min_size(egui::vec2(105.0, 34.0)))
                            .clicked()
                        {
                            self.repo_settings_page = Some(RepoSettingsPage::Local);
                        }
                    });
                });
            });
        ui.separator();
        self.repo_readme(ui, &repo);
        if self.repo_settings_page.is_some() && self.approval.is_none() && !self.show_settings {
            self.show_repo_settings(ctx, &repo, &folder, installed);
        }
    }

    fn show_repo_settings(
        &mut self,
        ctx: &Context,
        repo: &Repo,
        folder: &std::path::Path,
        installed: bool,
    ) {
        let Some(mut page) = self.repo_settings_page else {
            return;
        };
        let pages = [
            RepoSettingsPage::Local,
            RepoSettingsPage::Requirements,
            RepoSettingsPage::Launch,
        ]
        .map(|page| (page, page.title()));
        let (close, rect) = settings_dialog(
            ctx,
            egui::Id::new(("repo-settings", repo.id)),
            "Ajustes del repositorio",
            &repo.name,
            &mut page,
            &pages,
            |ui, page| match page {
                RepoSettingsPage::Local => {
                    self.repo_copy_settings(ui, ctx, repo, folder, installed)
                }
                RepoSettingsPage::Requirements => {
                    self.repo_requirements(ui, ctx, repo, folder, installed)
                }
                RepoSettingsPage::Launch => {
                    self.repo_launch_settings(ui, ctx, repo, folder, installed)
                }
            },
        );
        self.track_readme_dialog(rect);
        self.repo_settings_page = (!close).then_some(page);
    }

    fn show_general_settings(&mut self, ctx: &Context) {
        let mut page = self.settings_page;
        let mut saved = false;
        let (close, rect) = settings_dialog(
            ctx,
            egui::Id::new("global-settings"),
            "Configuración",
            "Gitstore",
            &mut page,
            &[
                (SettingsPage::General, "General"),
                (SettingsPage::Updates, "Actualizaciones"),
            ],
            |ui, page| match page {
                SettingsPage::General => {
                    Frame::new()
                        .fill(PANEL)
                        .inner_margin(12)
                        .corner_radius(4)
                        .show(ui, |ui| {
                            ui.strong("Carpeta para nuevos clones");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_library)
                                    .desired_width(ui.available_width()),
                            );
                            ui.add_space(4.0);
                            ui.strong("Ruta de Cargo");
                            ui.add(
                                TextEdit::singleline(&mut self.settings_cargo)
                                    .desired_width(ui.available_width()),
                            );
                        });
                    if ui
                        .add(Button::new("Guardar cambios").min_size(egui::vec2(140.0, 32.0)))
                        .clicked()
                    {
                        if PathBuf::from(self.settings_library.trim()).is_absolute()
                            && !self.settings_cargo.trim().is_empty()
                        {
                            self.settings.library = self.settings_library.trim().into();
                            self.settings.cargo = self.settings_cargo.trim().into();
                            self.save();
                            self.settings_error = None;
                            saved = true;
                        } else {
                            self.settings_error = Some(
                                "Indica una carpeta absoluta y un comando o ruta de Cargo.".into(),
                            );
                        }
                    }
                    if let Some(error) = &self.settings_error {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    }
                }
                SettingsPage::Updates => self.update_settings(ui, ctx),
            },
        );
        self.track_readme_dialog(rect);
        self.settings_page = page;
        self.show_settings = !(close || saved);
        if saved {
            ctx.request_repaint();
        }
    }

    fn track_readme_dialog(&mut self, rect: egui::Rect) {
        #[cfg(windows)]
        {
            self.readme_dialogs.push(rect);
        }
        #[cfg(not(windows))]
        let _ = rect;
    }

    fn repo_readme(&mut self, ui: &mut Ui, repo: &Repo) {
        if !self.reserve_web_readme(ui) {
            ScrollArea::vertical()
                .id_salt(("readme", repo.id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::new()
                        .inner_margin(Margin::symmetric(20, 12))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("README").strong().color(MUTED));
                                if let Some(Ok(Some(readme))) =
                                    self.repo_details.as_ref().map(|details| &details.readme)
                                {
                                    if readme.local {
                                        ui.weak("Copia local");
                                    }
                                }
                            });
                            ui.separator();
                            ui.add_space(8.0);
                            match self.repo_details.as_ref().map(|details| &details.readme) {
                                Some(Ok(Some(readme))) if !readme.text.trim().is_empty() => {
                                    let before = ui.ctx().output(|out| out.commands.len());
                                    CommonMarkViewer::new()
                                        .explicit_image_uri_scheme(true)
                                        .render_html_fn(Some(&|_, _| {}))
                                        .show(ui, &mut self.readme_cache, &readme.text);
                                    ui.ctx().output_mut(|out| {
                                        let commands = out.commands.split_off(before);
                                        out.commands.extend(commands.into_iter().filter_map(
                                            |command| {
                                                if let egui::OutputCommand::OpenUrl(mut link) =
                                                    command
                                                {
                                                    link.url =
                                                        backend::readme_link(repo, &link.url)?;
                                                    Some(egui::OutputCommand::OpenUrl(link))
                                                } else {
                                                    Some(command)
                                                }
                                            },
                                        ));
                                    });
                                }
                                Some(Ok(_)) => {
                                    ui.weak("Este repositorio no tiene un README disponible.");
                                }
                                Some(Err(err)) => {
                                    ui.label("No se pudo cargar el README.").on_hover_text(err);
                                    if ui.button("Reintentar").clicked() {
                                        self.reload_detail();
                                    }
                                }
                                None => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.weak("Cargando README…");
                                    });
                                }
                            }
                        });
                });
        }
    }

    fn reserve_web_readme(&mut self, ui: &mut Ui) -> bool {
        #[cfg(windows)]
        if self.readme_reader.available()
            && self
                .repo_details
                .as_ref()
                .is_some_and(|details| details.web_document.is_some())
        {
            let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
            let response = ui.allocate_rect(area, egui::Sense::hover());
            ui.painter()
                .rect_filled(response.rect, 0.0, Color32::from_rgb(13, 21, 33));
            self.readme_area = Some(response.rect);
            return true;
        }
        #[cfg(not(windows))]
        let _ = ui;
        false
    }

    fn repo_requirements(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        repo: &Repo,
        folder: &std::path::Path,
        installed: bool,
    ) {
        let loaded =
            (installed && folder.join(recipe::NAME).is_file()).then(|| Recipe::load(folder));
        let can_check = matches!(&loaded, Some(Ok(recipe)) if !recipe.requirements().is_empty());
        Frame::new()
            .fill(PANEL)
            .corner_radius(6)
            .inner_margin(16)
            .show(ui, |ui| {
                let summary = match &loaded {
                    Some(Ok(recipe)) if !recipe.is_runnable() => {
                        "Este repositorio contiene documentación."
                    }
                    Some(Ok(recipe)) if recipe.requirements().is_empty() => {
                        "El archivo gitstore.toml no declara requisitos para este sistema."
                    }
                    Some(Ok(_)) => "Comprueba las herramientas que declara este repositorio.",
                    Some(Err(_)) => {
                        "Revisa el archivo gitstore.toml para poder comprobar los requisitos."
                    }
                    None if !installed => {
                        "Clona el repositorio o vincula una copia local para ver sus requisitos."
                    }
                    None => "Este repositorio aún no tiene un archivo gitstore.toml.",
                };
                ui.label(RichText::new(summary).color(MUTED));
                if let Some(Ok(recipe)) = &loaded
                    && let Some(notes) = &recipe.notes
                {
                    ui.label(notes);
                }
                let action = Action::CheckRequirements;
                let button = Button::new(action.label()).min_size(egui::vec2(160.0, 32.0));
                if ui
                    .add_enabled(
                        can_check && self.worker.is_none() && self.approval.is_none(),
                        button,
                    )
                    .clicked()
                {
                    self.perform(ctx, action, repo.clone(), folder.to_owned());
                }
            });

        let recipe = match loaded {
            Some(Ok(recipe)) => recipe,
            Some(Err(err)) => {
                ui.colored_label(Color32::LIGHT_RED, err);
                return;
            }
            None => return,
        };
        for requirement in recipe.requirements() {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong(&requirement.name);
                ui.label(RichText::new(requirement.stage_labels()).color(MUTED));
            });
            ui.monospace(requirement.command());
        }
        if let Some(report) = self.requirements_reports.get(&repo.id)
            && report.recipe_source == recipe.source
        {
            ui.separator();
            ui.heading("Resultado de la comprobación");
            let text = match &report.result {
                Ok(detail) => RichText::new(detail).color(ACCENT),
                Err(detail) => RichText::new(detail).color(Color32::LIGHT_RED),
            };
            ui.add(egui::Label::new(text.monospace()).wrap().selectable(true));
        }
    }

    fn repo_copy_settings(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        repo: &Repo,
        folder: &std::path::Path,
        installed: bool,
    ) {
        let idle = self.worker.is_none();
        ui.label(
            RichText::new(folder.display().to_string())
                .monospace()
                .color(MUTED),
        );
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.folder_input)
                    .hint_text("Ruta de un clon existente")
                    .desired_width(310.0),
            );
            if ui
                .add_enabled(
                    idle && !self.folder_input.trim().is_empty(),
                    Button::new("Vincular carpeta"),
                )
                .clicked()
            {
                let repo = repo.clone();
                let path = PathBuf::from(self.folder_input.trim());
                self.start(ctx, "Verificando la carpeta", move || {
                    backend::link(&repo, &path)?;
                    Ok(Done::Linked(repo.id, path, "Carpeta vinculada.".into()))
                });
            }
        });
        if !installed {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Abrir carpeta").clicked() {
                self.complete(
                    backend::open_folder(folder).map(|_| Done::Message("Carpeta abierta.".into())),
                );
            }
            if ui
                .add_enabled(
                    idle && self.confirmed_account,
                    Button::new("Buscar actualizaciones"),
                )
                .clicked()
            {
                self.reload_detail();
            }
            if ui
                .add_enabled(
                    idle && self.confirmed_account,
                    Button::new("Actualizar copia"),
                )
                .clicked()
            {
                self.perform(ctx, Action::Update, repo.clone(), folder.to_owned());
            }
        });
    }

    fn repo_launch_settings(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        repo: &Repo,
        folder: &std::path::Path,
        installed: bool,
    ) {
        if !installed {
            ui.weak("Clona el repositorio o vincula una copia local para configurar su ejecución.");
            return;
        }
        let idle = self.worker.is_none();
        if folder.join(recipe::NAME).is_file() {
            ui.heading("gitstore.toml");
            match Recipe::load(folder) {
                Ok(recipe) => {
                    ui.monospace(recipe.commands());
                }
                Err(err) => {
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
            }
            if let Some(run) = self.running.get(&repo.id) {
                if ui.button("Ver actividad del proyecto").clicked() {
                    self.status = recipe::log_tail(&run.log);
                    self.show_log = true;
                }
            }
            return;
        }
        let local = self.settings.local.entry(repo.id).or_default();
        let mut changed = false;
        let mut action = None;
        ui.add_enabled_ui(idle, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Manifiesto");
                let input = ui.add(
                    TextEdit::singleline(&mut local.manifest)
                        .hint_text("Cargo.toml")
                        .desired_width(235.0),
                );
                if input.changed() {
                    local.targets.clear();
                    local.selected = 0;
                    changed = true;
                }
                if ui.button(Action::Detect.label()).clicked() {
                    action = Some(Action::Detect);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if !local.targets.is_empty() {
                    let name = local
                        .targets
                        .get(local.selected)
                        .map(Target::label)
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("cargo-binary")
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for (index, target) in local.targets.iter().enumerate() {
                                changed |= ui
                                    .selectable_value(&mut local.selected, index, target.label())
                                    .changed();
                            }
                        });
                }
                ui.selectable_value(&mut self.release, true, "Release");
                ui.selectable_value(&mut self.release, false, "Desarrollo");
                if ui.button(Action::Build.label()).clicked() {
                    action = Some(Action::Build);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        TextEdit::singleline(&mut local.executable)
                            .hint_text("Ruta de un ejecutable o resultado de Cargo")
                            .desired_width(310.0),
                    )
                    .changed()
                {
                    local.built_revision = None;
                    changed = true;
                }
                changed |= ui.checkbox(&mut local.console, "Abrir consola").changed();
            });
        });
        if changed {
            self.save();
        }
        if let Some(action) = action {
            self.perform(ctx, action, repo.clone(), folder.to_owned());
        }
    }

    fn perform(&mut self, ctx: &Context, action: Action, repo: Repo, folder: PathBuf) {
        let local = self
            .settings
            .local
            .get(&repo.id)
            .cloned()
            .unwrap_or_default();
        let tool = self.settings.cargo.clone();
        let release = self.release;
        match action {
            Action::Configure => self.repo_settings_page = Some(RepoSettingsPage::Launch),
            Action::Open => {
                if let Some(url) = self.running.get(&repo.id).and_then(|run| run.url.as_ref()) {
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                }
            }
            Action::Recipe | Action::CheckRequirements => match Recipe::load(&folder) {
                Ok(recipe) if !recipe.is_runnable() => {
                    self.complete(Err("Este repositorio es de documentación.".into()))
                }
                Ok(recipe) if local.approved_recipe.as_deref() == Some(&recipe.source) => {
                    self.use_recipe(ctx, action, repo, folder, recipe);
                }
                Ok(recipe) => self.approval = Some((action, repo, folder, recipe)),
                Err(err) => self.complete(Err(err)),
            },
            Action::Clone => self.start(ctx, "Clonando el repositorio", move || {
                backend::clone_repo(&repo, &folder)?;
                Ok(Done::Linked(repo.id, folder, "Repositorio clonado.".into()))
            }),
            Action::Update => self.start(ctx, "Actualizando el repositorio", move || {
                backend::update(&repo, &folder).map(Done::Updated)
            }),
            Action::Detect => self.start(ctx, "Buscando binarios de Cargo", move || {
                backend::link(&repo, &folder)?;
                backend::targets(&tool, &folder, &local.manifest)
                    .map(|targets| Done::Targets(repo.id, targets))
            }),
            Action::Build => self.start(ctx, "Compilando con Cargo", move || {
                backend::link(&repo, &folder)?;
                let target = match local.targets.get(local.selected) {
                    Some(target) => target.clone(),
                    None => {
                        let mut targets = backend::targets(&tool, &folder, &local.manifest)?;
                        if targets.len() != 1 {
                            return Ok(Done::Targets(repo.id, targets));
                        }
                        targets.remove(0)
                    }
                };
                let revision = backend::revision(&folder).ok();
                let (path, log) =
                    backend::build(&tool, &folder, &local.manifest, &target, release)?;
                Ok(Done::Built(repo.id, path, revision, log))
            }),
            Action::Run => self.start(ctx, "Abriendo la aplicación", move || {
                backend::run(&folder, &local.executable, local.console)?;
                Ok(Done::Message("Aplicación iniciada.".into()))
            }),
        }
    }

    fn use_recipe(
        &mut self,
        ctx: &Context,
        action: Action,
        repo: Repo,
        folder: PathBuf,
        recipe: Recipe,
    ) {
        let previous = self
            .settings
            .local
            .get(&repo.id)
            .and_then(|local| local.prepared_recipe.clone());
        let tool = self.settings.cargo.clone();
        let checking = action == Action::CheckRequirements;
        let message = if checking {
            "Comprobando requisitos"
        } else {
            "Preparando y ejecutando el proyecto"
        };
        if checking {
            self.requirements_reports.remove(&repo.id);
        }
        self.start(ctx, message, move || {
            let validate = || {
                backend::link(&repo, &folder)?;
                if Recipe::load(&folder)?.source != recipe.source {
                    return Err(
                        "gitstore.toml cambió. Revisa la receta y vuelve a intentarlo.".into(),
                    );
                }
                Ok(())
            };
            if checking {
                let result = validate()
                    .and_then(|_| recipe::review_requirements(repo.id, &folder, &recipe, &tool));
                return Ok(Done::RequirementsChecked(repo.id, recipe.source, result));
            }
            validate()?;
            let (running, key) =
                recipe::launch(repo.id, &folder, recipe, &tool, previous.as_deref())?;
            Ok(Done::RecipeStarted(repo.id, running, key))
        });
    }

    fn show_approval(&mut self, ctx: &Context) {
        let Some((action, repo, _, recipe)) = self.approval.as_ref() else {
            return;
        };
        let mut accepted = false;
        let mut canceled = false;
        let modal = layered_modal(ctx, egui::Id::new("recipe-approval")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("Revisar receta");
            ui.label(format!("Comandos de {}", repo.full_name()));
            ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| ui.monospace(recipe.commands()));
            let label = if *action == Action::CheckRequirements {
                "Autorizar receta y comprobar requisitos"
            } else {
                "Autorizar y ejecutar"
            };
            ui.horizontal_wrapped(|ui| {
                accepted = ui.button(label).clicked();
                canceled = ui.button("Cancelar").clicked();
            });
        });
        self.track_readme_dialog(modal.response.rect);
        let close = canceled || modal.should_close();
        if accepted || close {
            ctx.request_repaint();
        }
        if accepted {
            if let Some((action, repo, folder, recipe)) = self.approval.take() {
                self.settings
                    .local
                    .entry(repo.id)
                    .or_default()
                    .approved_recipe = Some(recipe.source.clone());
                self.save();
                self.use_recipe(ctx, action, repo, folder, recipe);
            }
        } else if close {
            self.approval = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll();
        #[cfg(windows)]
        {
            self.readme_area = None;
            self.readme_dialogs.clear();
        }
        self.running.retain(|_, run| !run.exited());
        if !self.running.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(url) = self.outgoing_url.take() {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }

        egui::TopBottomPanel::top("header").show(ctx, |ui| self.header(ui, ctx));
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                changed_log(ui, &mut self.show_log);
                if self.worker.is_some() {
                    ui.spinner();
                    ui.label(&self.busy);
                } else {
                    let text = self.status.lines().next().unwrap_or("Listo");
                    ui.label(RichText::new(text).color(if self.error {
                        Color32::LIGHT_RED
                    } else {
                        MUTED
                    }));
                }
            });
            if self.show_log && !self.status.is_empty() {
                ScrollArea::vertical()
                    .id_salt("activity")
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&self.status).monospace()).wrap());
                    });
            }
        });
        egui::SidePanel::left("catalog")
            .default_width(295.0)
            .min_width(245.0)
            .max_width(390.0)
            .show(ctx, |ui| {
                Frame::new()
                    .inner_margin(10)
                    .show(ui, |ui| self.sidebar(ui));
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(repo) = self
                .settings
                .repos
                .iter()
                .find(|repo| Some(repo.id) == self.selected)
                .cloned()
            {
                self.detail(ui, ctx, repo);
            } else {
                Frame::new().inner_margin(16).show(ui, |ui| {
                    ui.heading("Tu biblioteca");
                    ui.label("Inicia sesión en GitHub y sincroniza para cargar tus repositorios.");
                });
            }
        });
        if self.show_settings && self.approval.is_none() {
            self.show_general_settings(ctx);
        }
        self.show_approval(ctx);
        #[cfg(windows)]
        {
            let area = self.readme_area.zip(
                self.repo_details
                    .as_ref()
                    .and_then(|details| details.web_document.as_deref()),
            );
            if !self.readme_dialogs.is_empty() && egui::Popup::is_any_open(ctx) {
                let layers = ctx.memory(|memory| memory.areas().visible_layer_ids());
                self.readme_dialogs.extend(
                    layers
                        .into_iter()
                        .filter(|layer| egui::Popup::is_id_open(ctx, layer.id))
                        .filter_map(|layer| ctx.memory(|memory| memory.area_rect(layer.id))),
                );
            }
            self.readme_reader
                .display(_frame, ctx, area, &self.readme_dialogs);
        }
    }
}

fn layered_modal(ctx: &Context, id: egui::Id) -> egui::Modal {
    egui::Modal::new(id)
        .backdrop_color(Color32::TRANSPARENT)
        .frame(
            Frame::popup(&ctx.style())
                .fill(Color32::from_rgb(20, 28, 40))
                .corner_radius(0)
                .shadow(egui::epaint::Shadow::NONE),
        )
}

fn settings_dialog<Page: Copy + PartialEq>(
    ctx: &Context,
    id: egui::Id,
    title: &str,
    sidebar_title: &str,
    page: &mut Page,
    pages: &[(Page, &str)],
    content: impl FnOnce(&mut Ui, Page),
) -> (bool, egui::Rect) {
    let screen = ctx.content_rect();
    let width = (screen.width() - 48.0).min(780.0);
    let height = (screen.height() - 120.0).min(410.0);
    let sidebar_width = 212.0;
    let mut close = false;
    let modal = layered_modal(ctx, id)
        .frame(
            Frame::new()
                .fill(Color32::from_rgb(20, 28, 40))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(55, 71, 88))),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            Frame::new()
                .fill(PANEL)
                .inner_margin(Margin::symmetric(16, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong(title);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            close = ui.button("Cerrar").clicked();
                        });
                    });
                });
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                Frame::new().fill(PANEL).inner_margin(12).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(sidebar_width - 24.0);
                        ui.set_min_height(height - 24.0);
                        ui.spacing_mut().item_spacing.y = 5.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(sidebar_title)
                                    .size(16.0)
                                    .strong()
                                    .color(ACCENT),
                            )
                            .truncate(),
                        );
                        ui.add_space(9.0);
                        for &(item, label) in pages {
                            let selected = *page == item;
                            let button = Button::new(RichText::new(label).size(14.0))
                                .selected(selected)
                                .min_size(egui::vec2(ui.available_width(), 34.0));
                            if ui.add(button).clicked() {
                                *page = item;
                            }
                        }
                    });
                });
                Frame::new()
                    .inner_margin(Margin::symmetric(20, 14))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(10.0, 9.0);
                            ui.set_width(width - sidebar_width - 40.0);
                            if let Some((_, label)) = pages.iter().find(|(item, _)| item == page) {
                                ui.heading(RichText::new(*label).size(22.0).strong());
                                ui.add_space(6.0);
                                ScrollArea::vertical()
                                    .id_salt((id, label))
                                    .max_height(height - 72.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| content(ui, *page));
                            }
                        });
                    });
            });
        });
    let closed = close || modal.should_close();
    if closed {
        ctx.request_repaint();
    }
    (closed, modal.response.rect)
}

fn changed_log(ui: &mut Ui, open: &mut bool) {
    ui.toggle_value(open, "Actividad");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_primary_action_from_copy_and_binary() {
        assert_eq!(
            primary_action(false, None, false, false, false),
            Action::Clone
        );
        assert_eq!(
            primary_action(true, Some(CopyStatus::Update), true, true, false),
            Action::Update
        );
        assert_eq!(
            primary_action(true, Some(CopyStatus::Current), true, true, false),
            Action::Run
        );
        assert_eq!(
            primary_action(true, Some(CopyStatus::Current), true, true, true),
            Action::Build
        );
        assert_eq!(
            primary_action(true, Some(CopyStatus::Dirty), true, true, false),
            Action::Run
        );
        assert_eq!(
            primary_action(true, None, false, false, false),
            Action::Configure
        );
    }
}
