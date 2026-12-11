//! Gerenciador de Extensões e Scripts + Loja (`neoveg-marketplace`):
//!
//! - **Catálogo (Loja):** consulta `LARPFX-ori/neoveg-marketplace`, filtra por
//!   tipo (`Extensões`, `Scripts C#`, `Scripts Python`), status (`Todos`,
//!   `Instalados`, `Atualizações`), instala, atualiza em lote e remove.
//! - **Extensões:** lista todas as extensões da loja e da pasta `extensions/`
//!   (código-fonte `extensao.json` e `.dll`), permite ativar/desativar (salvo
//!   em `Preferências` com recarga imediata), executar comandos carregados,
//!   instalar arquivo local (`.cs`/`.dll`) e ver erros de carregamento.
//! - **Scripts:** lista scripts locais (`scripts/`) e instalados pela loja,
//!   permite executar, instalar `.cs`, remover e abrir a pasta.

use super::{App, DockTab};
use eframe::egui;
use neoveg_common::{tr, tr_args, util};
use neoveg_engine::store::{self, InstalledPackage, PackageKind, StoreIndex, StorePackage};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Sub-aba ativa do Gerenciador de Extensões e Scripts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ManagerTab {
    #[default]
    Catalog,
    Extensions,
    Scripts,
}

/// Filtro de status no Catálogo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StoreFilter {
    #[default]
    All,
    Installed,
    Updates,
}

/// Filtro por tipo de pacote no Catálogo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KindFilter {
    #[default]
    All,
    Extensions,
    ScriptsCs,
    ScriptsPy,
}

impl KindFilter {
    fn matches(self, kind: PackageKind) -> bool {
        match self {
            KindFilter::All => true,
            KindFilter::Extensions => kind == PackageKind::Extension,
            KindFilter::ScriptsCs => kind == PackageKind::ScriptCs,
            KindFilter::ScriptsPy => kind == PackageKind::ScriptPy,
        }
    }
}

/// Resultado de uma instalação ou remoção.
enum StoreOp {
    Installed(Box<InstalledPackage>),
    Removed(String),
}

/// Estado do gerenciador e da loja entre quadros.
#[derive(Default)]
pub(crate) struct StoreState {
    pub(crate) tab: ManagerTab,
    requested: bool,
    loading: Option<Receiver<Result<StoreIndex, String>>>,
    index: Option<StoreIndex>,
    error: Option<String>,
    installed: Vec<InstalledPackage>,
    installed_loaded: bool,
    /// Pacote em instalação ou remoção.
    busy: Option<(String, Receiver<Result<StoreOp, String>>)>,
    /// Fila de atualizações em lote (*Atualizar tudo*).
    update_queue: Vec<StorePackage>,
    search: String,
    filter: StoreFilter,
    kind_filter: KindFilter,
}

/// O que o usuário pediu na aba Catálogo.
enum StoreAction {
    Refresh,
    Install(Box<StorePackage>),
    UpdateAll(Vec<StorePackage>),
    Remove(String),
    Run(PathBuf),
    OpenPage(String),
    OpenFolder,
    OpenExtensionsTab,
}

/// Origem de uma extensão ou script local no gerenciador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalOrigin {
    Store,
    BundledSource,
    LocalDll,
    LocalScript,
}

/// Entrada de extensão exibida na aba *Extensões*.
#[derive(Clone, Debug)]
struct ManagedExtension {
    id: String,
    name: String,
    version: String,
    author: String,
    license: String,
    description: String,
    origin: LocalOrigin,
    path: PathBuf,
}

/// Entrada de script exibida na aba *Scripts*.
#[derive(Clone, Debug)]
struct ManagedScript {
    id: String,
    name: String,
    kind: PackageKind,
    origin: LocalOrigin,
    path: PathBuf,
    description: String,
}

/// Uma linha do catálogo: o pacote remoto e/ou o instalado.
struct Row {
    catalog: Option<StorePackage>,
    installed: Option<InstalledPackage>,
}

impl Row {
    fn package(&self) -> Option<&StorePackage> {
        self.catalog
            .as_ref()
            .or(self.installed.as_ref().map(|i| &i.package))
    }

    fn has_update(&self) -> bool {
        match (&self.catalog, &self.installed) {
            (Some(c), Some(i)) => {
                store::compare_versions(&c.versao, &i.package.versao) == Ordering::Greater
            }
            _ => false,
        }
    }
}

/// Abre um endereço `https://` no navegador padrão.
pub(crate) fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("endereço inválido".into());
    }
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn matches_search(p: &StorePackage, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty()
        || p.id.to_lowercase().contains(&q)
        || p.nome.to_lowercase().contains(&q)
        || p.descricao.to_lowercase().contains(&q)
        || p.autor.to_lowercase().contains(&q)
        || p.tags.iter().any(|t| t.to_lowercase().contains(&q))
}

fn matches_text(fields: &[&str], query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&q))
}

/// Lista todas as extensões (da loja + pastas `extensao.json` + `.dll` locais).
fn collect_managed_extensions(
    ext_dir: &Path,
    installed: &[InstalledPackage],
) -> Vec<ManagedExtension> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for p in installed
        .iter()
        .filter(|p| p.package.tipo == PackageKind::Extension)
    {
        seen.insert(p.package.id.to_ascii_lowercase());
        out.push(ManagedExtension {
            id: p.package.id.clone(),
            name: p.package.nome.clone(),
            version: p.package.versao.clone(),
            author: p.package.autor.clone(),
            license: p.package.licenca.clone(),
            description: p.package.descricao.clone(),
            origin: LocalOrigin::Store,
            path: p.entry_path(),
        });
    }

    for (id, manifest) in neoveg_scripting::find_source_extensions(ext_dir) {
        if seen.insert(id.to_ascii_lowercase()) {
            out.push(ManagedExtension {
                name: id.clone(),
                id,
                version: String::new(),
                author: String::new(),
                license: String::new(),
                description: String::new(),
                origin: LocalOrigin::BundledSource,
                path: manifest,
            });
        }
    }

    for dll in neoveg_scripting::find_extension_files(&[ext_dir.to_path_buf()]) {
        let stem = dll
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if !stem.is_empty() && seen.insert(stem.to_ascii_lowercase()) {
            out.push(ManagedExtension {
                name: stem.clone(),
                id: stem,
                version: String::new(),
                author: String::new(),
                license: String::new(),
                description: String::new(),
                origin: LocalOrigin::LocalDll,
                path: dll,
            });
        }
    }

    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    out
}

/// Lista todos os scripts (pasta `scripts/` + scripts instalados pela loja).
fn collect_managed_scripts(
    scripts_dir: &Path,
    installed: &[InstalledPackage],
) -> Vec<ManagedScript> {
    let mut out = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    for p in installed.iter().filter(|p| {
        matches!(
            p.package.tipo,
            PackageKind::ScriptCs | PackageKind::ScriptPy
        )
    }) {
        let ep = p.entry_path();
        seen_paths.insert(ep.to_string_lossy().to_ascii_lowercase());
        out.push(ManagedScript {
            id: p.package.id.clone(),
            name: p.package.nome.clone(),
            kind: p.package.tipo,
            origin: LocalOrigin::Store,
            path: ep,
            description: p.package.descricao.clone(),
        });
    }

    if let Ok(rd) = std::fs::read_dir(scripts_dir) {
        for entry in rd.flatten().take(500) {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let kind = match ext.as_str() {
                "cs" | "dll" => PackageKind::ScriptCs,
                "py" => PackageKind::ScriptPy,
                _ => continue,
            };
            let key = p.to_string_lossy().to_ascii_lowercase();
            if !seen_paths.insert(key) {
                continue;
            }
            let name = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push(ManagedScript {
                id: name.clone(),
                name,
                kind,
                origin: LocalOrigin::LocalScript,
                path: p,
                description: String::new(),
            });
        }
    }

    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    out
}

/// Instala um arquivo `.dll` ou `.cs` escolhido pelo usuário na pasta `extensions/`.
fn install_local_extension_file(src: &Path, ext_dir: &Path) -> Result<String, String> {
    if !src.is_file() {
        return Err("arquivo não encontrado".into());
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "nome de arquivo inválido".to_string())?;
    std::fs::create_dir_all(ext_dir).map_err(|e| e.to_string())?;

    match ext.as_str() {
        "dll" => {
            let dst = ext_dir.join(format!("{stem}.dll"));
            std::fs::copy(src, &dst).map_err(|e| e.to_string())?;
            Ok(stem.to_string())
        }
        "cs" => {
            let slug: String = stem
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            let dir_name = slug.trim_matches('-');
            let folder = ext_dir.join(if dir_name.is_empty() {
                "extensao-local"
            } else {
                dir_name
            });
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let cs_name = format!("{stem}.cs");
            std::fs::copy(src, folder.join(&cs_name)).map_err(|e| e.to_string())?;
            let manifest = serde_json::json!({
                "formato": 1,
                "fontes": [cs_name],
            });
            let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
            std::fs::write(folder.join("extensao.json"), format!("{json}\n"))
                .map_err(|e| e.to_string())?;
            Ok(folder
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| stem.to_string()))
        }
        _ => Err("selecione um arquivo .cs ou .dll".into()),
    }
}

/// Instala um arquivo `.cs`, `.dll` ou `.py` na pasta `scripts/`.
fn install_local_script_file(src: &Path, scripts_dir: &Path) -> Result<String, String> {
    if !src.is_file() {
        return Err("arquivo não encontrado".into());
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "cs" | "dll" | "py") {
        return Err("selecione um arquivo .cs, .dll ou .py".into());
    }
    let fname = src
        .file_name()
        .ok_or_else(|| "nome de arquivo inválido".to_string())?;
    std::fs::create_dir_all(scripts_dir).map_err(|e| e.to_string())?;
    std::fs::copy(src, scripts_dir.join(fname)).map_err(|e| e.to_string())?;
    Ok(fname.to_string_lossy().to_string())
}

impl App {
    /// Abre e traz à frente o Gerenciador de Extensões e Scripts na sub-aba pedida.
    pub(crate) fn open_extension_manager(&mut self, tab: ManagerTab) {
        self.store.tab = tab;
        self.dock_visible = true;
        self.closed_tabs.remove(&DockTab::Store);
        self.detached_tabs.remove(&DockTab::Store);
        self.dock_tab = DockTab::Store;
        self.pending_dock_focus = Some(DockTab::Store);
    }

    fn store_start_fetch(&mut self) {
        if self.store.loading.is_some() {
            return;
        }
        self.store.requested = true;
        self.store.error = None;
        let (tx, rx) = mpsc::channel();
        let spawned = util::spawn("loja-catalogo", move || {
            let r = util::guard("catálogo da loja", store::fetch_index)
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = tx.send(r);
        });
        match spawned {
            Ok(()) => self.store.loading = Some(rx),
            Err(e) => self.store.error = Some(e),
        }
    }

    fn store_start_op(&mut self, id: String, install: Option<StorePackage>) {
        if self.store.busy.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let op_id = id.clone();
        let spawned = util::spawn("loja-pacote", move || {
            let r = util::guard("pacote da loja", || match install {
                Some(pkg) => store::install(&pkg)
                    .map(|i| StoreOp::Installed(Box::new(i)))
                    .map_err(|e| e.to_string()),
                None => store::uninstall(&op_id)
                    .map(|()| StoreOp::Removed(op_id.clone()))
                    .map_err(|e| e.to_string()),
            })
            .and_then(|r| r);
            let _ = tx.send(r);
        });
        match spawned {
            Ok(()) => self.store.busy = Some((id, rx)),
            Err(e) => self.set_status(e),
        }
    }

    fn store_poll(&mut self, ctx: &egui::Context) {
        let lang = self.lang();
        if !self.store.installed_loaded {
            self.store.installed = store::list_installed();
            self.store.installed_loaded = true;
        }
        if let Some(rx) = &self.store.loading {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
                Err(TryRecvError::Disconnected) => self.store.loading = None,
                Ok(r) => {
                    self.store.loading = None;
                    match r {
                        Ok(index) => {
                            for s in &index.skipped {
                                util::log_warn(&format!("loja: pacote descartado: {s}"));
                            }
                            self.store.index = Some(index);
                        }
                        Err(e) => {
                            util::log_warn(&format!("loja: catálogo: {e}"));
                            self.store.error = Some(e);
                        }
                    }
                }
            }
        }
        let mut done = None;
        if let Some((_, rx)) = &self.store.busy {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
                Err(TryRecvError::Disconnected) => {
                    done = Some(Err(tr(lang, "a operação foi interrompida").to_string()));
                }
                Ok(r) => done = Some(r),
            }
        }
        if let Some(r) = done {
            self.store.busy = None;
            let was_extension = |id: &str, list: &[store::InstalledPackage]| {
                list.iter()
                    .any(|p| p.package.id == id && p.package.tipo == PackageKind::Extension)
            };
            let removed_ext =
                matches!(&r, Ok(StoreOp::Removed(id)) if was_extension(id, &self.store.installed));
            self.store.installed = store::list_installed();
            match r {
                Ok(StoreOp::Installed(p)) => {
                    let name = p.package.nome.clone();
                    let ver = p.package.versao.clone();
                    if p.package.tipo == PackageKind::Extension {
                        // a extensão nova entra sem reiniciar
                        self.start_extensions_load(ctx);
                        self.set_status(tr_args(
                            lang,
                            "Instalado: {name} {ver}. Os comandos ficam em Ferramentas > Extensões.",
                            &[("name", &name), ("ver", &ver)],
                        ));
                    } else {
                        self.set_status(tr_args(
                            lang,
                            "Instalado: {name} {ver}",
                            &[("name", &name), ("ver", &ver)],
                        ));
                    }
                }
                Ok(StoreOp::Removed(id)) if removed_ext => {
                    self.start_extensions_load(ctx);
                    self.set_status(tr_args(
                        lang,
                        "Removido: {name}. A extensão sai ao reiniciar o Neoveg.",
                        &[("name", &id)],
                    ));
                }
                Ok(StoreOp::Removed(id)) => {
                    self.set_status(tr_args(lang, "Removido: {name}", &[("name", &id)]));
                }
                Err(e) => {
                    util::log_warn(&format!("loja: {e}"));
                    self.set_status(tr_args(lang, "Loja de scripts: {err}", &[("err", &e)]));
                }
            }
            if let Some(next) = self.store.update_queue.pop() {
                self.store_start_op(next.id.clone(), Some(next));
            }
        }
    }

    fn store_rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        if let Some(index) = &self.store.index {
            for p in &index.packages {
                rows.push(Row {
                    catalog: Some(p.clone()),
                    installed: self
                        .store
                        .installed
                        .iter()
                        .find(|i| i.package.id == p.id)
                        .cloned(),
                });
            }
        }
        // instalados que saíram do catálogo (ou catálogo ainda não baixado)
        for i in &self.store.installed {
            if !rows
                .iter()
                .any(|r| r.catalog.as_ref().map(|c| &c.id) == Some(&i.package.id))
            {
                rows.push(Row {
                    catalog: None,
                    installed: Some(i.clone()),
                });
            }
        }
        let query = self.store.search.clone();
        let filter = self.store.filter;
        let kind_filter = self.store.kind_filter;
        rows.retain(|r| {
            let Some(p) = r.package() else {
                return false;
            };
            let keep = match filter {
                StoreFilter::All => true,
                StoreFilter::Installed => r.installed.is_some(),
                StoreFilter::Updates => r.has_update(),
            };
            keep && kind_filter.matches(p.tipo) && matches_search(p, &query)
        });
        rows
    }

    pub(crate) fn store_tab(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let ctx = ui.ctx().clone();
        if !self.store.requested {
            self.store_start_fetch();
        }
        self.store_poll(&ctx);

        // Barra superior de sub-abas do Gerenciador de Extensões e Scripts
        egui::Frame::NONE
            .fill(self.theme.toolbar_bg)
            .stroke(egui::Stroke::new(1.0_f32, self.theme.border_subtle))
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.store.tab,
                        ManagerTab::Catalog,
                        tr(lang, "Catálogo (Loja)"),
                    );
                    ui.selectable_value(
                        &mut self.store.tab,
                        ManagerTab::Extensions,
                        tr(lang, "Extensões"),
                    );
                    ui.selectable_value(
                        &mut self.store.tab,
                        ManagerTab::Scripts,
                        tr(lang, "Scripts"),
                    );
                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.store.search)
                            .hint_text(tr(lang, "Buscar scripts"))
                            .desired_width(180.0),
                    );
                });
            });
        ui.add_space(4.0);

        match self.store.tab {
            ManagerTab::Catalog => self.store_catalog_view(ui),
            ManagerTab::Extensions => self.manager_extensions_view(ui),
            ManagerTab::Scripts => self.manager_scripts_view(ui),
        }
    }

    fn store_catalog_view(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let current = env!("CARGO_PKG_VERSION");
        let loading = self.store.loading.is_some();
        let busy_id = self.store.busy.as_ref().map(|(id, _)| id.clone());
        let updatable = self.store_updatable_packages(current);
        let updates = updatable.len().to_string();
        let mut action: Option<StoreAction> = None;

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!loading, egui::Button::new(tr(lang, "Atualizar catálogo")))
                .clicked()
            {
                action = Some(StoreAction::Refresh);
            }
            if loading {
                ui.spinner();
            }
            ui.separator();
            ui.selectable_value(&mut self.store.filter, StoreFilter::All, tr(lang, "Todos"));
            ui.selectable_value(
                &mut self.store.filter,
                StoreFilter::Installed,
                tr(lang, "Instalados"),
            );
            ui.selectable_value(
                &mut self.store.filter,
                StoreFilter::Updates,
                tr_args(lang, "Atualizações ({n})", &[("n", &updates)]),
            );
            ui.separator();
            ui.selectable_value(
                &mut self.store.kind_filter,
                KindFilter::All,
                tr(lang, "Todos os tipos"),
            );
            ui.selectable_value(
                &mut self.store.kind_filter,
                KindFilter::Extensions,
                tr(lang, "Extensões"),
            );
            ui.selectable_value(
                &mut self.store.kind_filter,
                KindFilter::ScriptsCs,
                tr(lang, "Script C#"),
            );
            ui.selectable_value(
                &mut self.store.kind_filter,
                KindFilter::ScriptsPy,
                tr(lang, "Script Python"),
            );
            if !updatable.is_empty()
                && ui
                    .add_enabled(
                        busy_id.is_none(),
                        egui::Button::new(tr(lang, "Atualizar tudo")),
                    )
                    .clicked()
            {
                action = Some(StoreAction::UpdateAll(updatable));
            }
            ui.separator();
            if ui.button(tr(lang, "Abrir pasta da loja")).clicked() {
                action = Some(StoreAction::OpenFolder);
            }
        });
        if let Some(e) = &self.store.error {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr_args(
                    lang,
                    "Não foi possível baixar o catálogo: {err}",
                    &[("err", e)],
                ),
            );
        }
        ui.separator();

        let rows = self.store_rows();
        egui::ScrollArea::vertical()
            .id_salt("store_catalog_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if rows.is_empty() {
                    let msg = if loading {
                        tr(lang, "Baixando o catálogo...")
                    } else {
                        tr(lang, "Nenhum pacote encontrado.")
                    };
                    ui.weak(msg);
                }
                for row in &rows {
                    let Some(p) = row.package() else {
                        continue;
                    };
                    ui.push_id(&p.id, |ui| {
                        ui.group(|ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.strong(&p.nome);
                                ui.weak(format!("{} · {}", p.versao, tr(lang, p.tipo.label())));
                                if let Some(i) = &row.installed {
                                    ui.label(
                                        egui::RichText::new(tr_args(
                                            lang,
                                            "instalado {ver}",
                                            &[("ver", &i.package.versao)],
                                        ))
                                        .color(self.theme.accent),
                                    );
                                }
                            });
                            ui.label(&p.descricao);
                            ui.small(tr_args(
                                lang,
                                "Autor: {author} · Licença: {license}",
                                &[("author", &p.autor), ("license", &p.licenca)],
                            ));
                            if !p.tags.is_empty() {
                                ui.small(p.tags.join(", "));
                            }
                            ui.horizontal_wrapped(|ui| {
                                let busy = busy_id.is_some();
                                if busy_id.as_deref() == Some(p.id.as_str()) {
                                    ui.spinner();
                                }
                                let compatible = p.compatible_with(current);
                                let offer = match (&row.catalog, &row.installed) {
                                    (Some(c), None) => Some((c, tr(lang, "Instalar").to_string())),
                                    (Some(c), Some(_)) if row.has_update() => Some((
                                        c,
                                        tr_args(
                                            lang,
                                            "Atualizar para {ver}",
                                            &[("ver", &c.versao)],
                                        ),
                                    )),
                                    _ => None,
                                };
                                if let Some((c, label)) = offer {
                                    let resp = ui.add_enabled(
                                        compatible && !busy,
                                        egui::Button::new(label),
                                    );
                                    if resp.clicked() {
                                        action = Some(StoreAction::Install(Box::new(c.clone())));
                                    }
                                }
                                if !compatible {
                                    ui.weak(tr_args(
                                        lang,
                                        "Requer Neoveg {ver}",
                                        &[("ver", &p.neoveg_min)],
                                    ));
                                }
                                if let Some(i) = &row.installed {
                                    if i.package.tipo == PackageKind::Extension {
                                        if ui.button(tr(lang, "Gerenciar")).clicked() {
                                            action = Some(StoreAction::OpenExtensionsTab);
                                        }
                                    } else {
                                        let runnable = i.package.tipo == PackageKind::ScriptCs;
                                        let run = ui
                                            .add_enabled(
                                                runnable && !busy,
                                                egui::Button::new(tr(lang, "Executar")),
                                            )
                                            .on_disabled_hover_text(tr(
                                                lang,
                                                "Este tipo de pacote ainda não pode ser executado pela Loja.",
                                            ));
                                        if run.clicked() {
                                            action = Some(StoreAction::Run(i.entry_path()));
                                        }
                                    }
                                    if ui
                                        .add_enabled(!busy, egui::Button::new(tr(lang, "Remover")))
                                        .clicked()
                                    {
                                        action = Some(StoreAction::Remove(i.package.id.clone()));
                                    }
                                }
                                if ui.button(tr(lang, "Página")).clicked() {
                                    action = Some(StoreAction::OpenPage(p.page_url()));
                                }
                            });
                        });
                    });
                }
            });

        match action {
            Some(StoreAction::Refresh) => self.store_start_fetch(),
            Some(StoreAction::Install(p)) => self.store_start_op(p.id.clone(), Some(*p)),
            Some(StoreAction::UpdateAll(mut list)) => {
                if let Some(first) = list.pop() {
                    self.store.update_queue = list;
                    self.store_start_op(first.id.clone(), Some(first));
                }
            }
            Some(StoreAction::Remove(id)) => self.store_start_op(id, None),
            Some(StoreAction::Run(path)) => self.run_script_path(path),
            Some(StoreAction::OpenPage(url)) => {
                if let Err(e) = open_url(&url) {
                    self.set_status(e);
                }
            }
            Some(StoreAction::OpenFolder) => {
                let dir = store::store_dir();
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = crate::crash_report::open_folder(&dir) {
                    self.set_status(e);
                }
            }
            Some(StoreAction::OpenExtensionsTab) => {
                self.store.tab = ManagerTab::Extensions;
            }
            None => {}
        }
    }

    fn manager_extensions_view(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let ctx = ui.ctx().clone();
        let (ext_loading, loaded_cmds, ext_errors) = {
            let st = self
                .extensions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (st.loading, st.commands.clone(), st.errors.clone())
        };
        let ext_dir = Self::extensions_dir();
        let mut items = collect_managed_extensions(&ext_dir, &self.store.installed);
        let q = self.store.search.clone();
        items
            .retain(|e| matches_text(&[&e.id, &e.name, &e.description, &e.author, &e.license], &q));

        let mut reload_now = false;
        let mut toggle_ext: Option<(String, bool)> = None;
        let mut remove_store_id: Option<String> = None;
        let mut remove_dll_path: Option<PathBuf> = None;
        let mut run_cmd: Option<(String, String)> = None;

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !ext_loading,
                    egui::Button::new(tr(lang, "Recarregar extensões")),
                )
                .clicked()
            {
                reload_now = true;
            }
            if ext_loading {
                ui.spinner();
            }
            if ui
                .button(tr(lang, "Instalar arquivo (.cs / .dll)..."))
                .clicked()
            {
                if let Some(src) = rfd::FileDialog::new()
                    .add_filter(tr(lang, "Extensões Neoveg"), &["cs", "dll"])
                    .pick_file()
                {
                    match install_local_extension_file(&src, &ext_dir) {
                        Ok(id) => {
                            self.prefs.set_extension_enabled(&id, true);
                            let _ = self.prefs.save();
                            reload_now = true;
                            self.set_status(tr_args(
                                lang,
                                "Extensão instalada: {name}",
                                &[("name", &id)],
                            ));
                        }
                        Err(e) => self.set_status(tr_args(lang, "Erro: {err}", &[("err", &e)])),
                    }
                }
            }
            if ui.button(tr(lang, "Abrir pasta de extensões")).clicked() {
                let _ = std::fs::create_dir_all(&ext_dir);
                if let Err(e) = crate::crash_report::open_folder(&ext_dir) {
                    self.set_status(tr_args(lang, "Erro: {err}", &[("err", &e)]));
                }
            }
        });

        if !ext_errors.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, ext_errors.join(" | "));
        }
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("manager_extensions_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if items.is_empty() {
                    ui.weak(tr(lang, "Nenhuma extensão instalada"));
                }
                for ext in &items {
                    let mut enabled = !self.prefs.is_extension_disabled(&ext.id);
                    ui.push_id(("ext_mgr", &ext.id), |ui| {
                        ui.group(|ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                if ui.checkbox(&mut enabled, "").changed() {
                                    toggle_ext = Some((ext.id.clone(), enabled));
                                }
                                ui.strong(&ext.name);
                                let origin_lbl = match ext.origin {
                                    LocalOrigin::Store => tr(lang, "Loja"),
                                    LocalOrigin::BundledSource => tr(lang, "Local / Fábrica"),
                                    LocalOrigin::LocalDll => "DLL",
                                    LocalOrigin::LocalScript => "Script",
                                };
                                if ext.version.is_empty() {
                                    ui.weak(origin_lbl);
                                } else {
                                    ui.weak(format!("{} · {}", ext.version, origin_lbl));
                                }
                                let status_txt = if enabled {
                                    tr(lang, "Ativa")
                                } else {
                                    tr(lang, "Desativada")
                                };
                                let status_col = if enabled {
                                    self.theme.accent
                                } else {
                                    self.theme.text_muted
                                };
                                ui.label(egui::RichText::new(status_txt).color(status_col));
                            });
                            if !ext.description.is_empty() {
                                ui.label(&ext.description);
                            }
                            if !ext.author.is_empty() || !ext.license.is_empty() {
                                ui.small(tr_args(
                                    lang,
                                    "Autor: {author} · Licença: {license}",
                                    &[("author", &ext.author), ("license", &ext.license)],
                                ));
                            }
                            // Comandos carregados pertencentes a esta extensão
                            let cmds: Vec<_> = loaded_cmds
                                .iter()
                                .filter(|c| {
                                    c.extension.eq_ignore_ascii_case(&ext.id)
                                        || c.extension.eq_ignore_ascii_case(&ext.name)
                                })
                                .filter(|c| {
                                    !loaded_cmds
                                        .iter()
                                        .any(|k| k.parent.as_deref() == Some(c.id.as_str()))
                                })
                                .collect();
                            ui.horizontal_wrapped(|ui| {
                                for c in cmds {
                                    if ui
                                        .add_enabled(
                                            enabled && c.enabled,
                                            egui::Button::new(&c.display_name),
                                        )
                                        .clicked()
                                    {
                                        run_cmd = Some((c.id.clone(), c.display_name.clone()));
                                    }
                                }
                                if ext.origin == LocalOrigin::Store {
                                    if ui
                                        .add_enabled(
                                            self.store.busy.is_none(),
                                            egui::Button::new(tr(lang, "Remover")),
                                        )
                                        .clicked()
                                    {
                                        remove_store_id = Some(ext.id.clone());
                                    }
                                } else if ext.origin == LocalOrigin::LocalDll
                                    && ui.button(tr(lang, "Remover")).clicked()
                                {
                                    remove_dll_path = Some(ext.path.clone());
                                }
                            });
                        });
                    });
                }
            });

        if let Some((id, en)) = toggle_ext {
            self.prefs.set_extension_enabled(&id, en);
            let _ = self.prefs.save();
            reload_now = true;
        }
        if let Some(id) = remove_store_id {
            self.store_start_op(id, None);
        }
        if let Some(p) = remove_dll_path {
            if let Err(e) = std::fs::remove_file(&p) {
                self.set_status(tr_args(lang, "Erro: {err}", &[("err", &e.to_string())]));
            } else {
                reload_now = true;
            }
        }
        if reload_now {
            self.start_extensions_load(&ctx);
        }
        if let Some((id, name)) = run_cmd {
            self.run_extension_command(id, name);
        }
    }

    fn manager_scripts_view(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang();
        let scripts_dir = Self::scripts_dir();
        let mut items = collect_managed_scripts(&scripts_dir, &self.store.installed);
        let q = self.store.search.clone();
        items.retain(|s| matches_text(&[&s.id, &s.name, &s.description], &q));

        let mut run_path: Option<PathBuf> = None;
        let mut remove_store_id: Option<String> = None;

        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr(lang, "Executar script (.cs/.dll)..."))
                .clicked()
            {
                self.run_script_dialog();
            }
            if ui
                .button(tr(lang, "Instalar arquivo (.cs / .dll)..."))
                .clicked()
            {
                if let Some(src) = rfd::FileDialog::new()
                    .add_filter(tr(lang, "Scripts Neoveg"), &["cs", "dll", "py"])
                    .pick_file()
                {
                    match install_local_script_file(&src, &scripts_dir) {
                        Ok(name) => {
                            self.set_status(tr_args(
                                lang,
                                "Script instalado: {name}",
                                &[("name", &name)],
                            ));
                        }
                        Err(e) => self.set_status(tr_args(lang, "Erro: {err}", &[("err", &e)])),
                    }
                }
            }
            if ui.button(tr(lang, "Abrir pasta de scripts")).clicked() {
                let _ = std::fs::create_dir_all(&scripts_dir);
                if let Err(e) = crate::crash_report::open_folder(&scripts_dir) {
                    self.set_status(tr_args(lang, "Erro: {err}", &[("err", &e)]));
                }
            }
        });
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("manager_scripts_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if items.is_empty() {
                    ui.weak(tr(lang, "Nenhum script na pasta"));
                }
                for sc in &items {
                    ui.push_id(("script_mgr", &sc.path), |ui| {
                        ui.group(|ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.strong(&sc.name);
                                let origin = match sc.origin {
                                    LocalOrigin::Store => tr(lang, "Loja"),
                                    _ => tr(lang, "Local / Fábrica"),
                                };
                                ui.weak(format!("{} · {}", tr(lang, sc.kind.label()), origin));
                            });
                            if !sc.description.is_empty() {
                                ui.label(&sc.description);
                            }
                            ui.horizontal_wrapped(|ui| {
                                let runnable = sc.kind == PackageKind::ScriptCs;
                                if ui
                                    .add_enabled(runnable, egui::Button::new(tr(lang, "Executar")))
                                    .clicked()
                                {
                                    run_path = Some(sc.path.clone());
                                }
                                if sc.origin == LocalOrigin::Store
                                    && ui
                                        .add_enabled(
                                            self.store.busy.is_none(),
                                            egui::Button::new(tr(lang, "Remover")),
                                        )
                                        .clicked()
                                {
                                    remove_store_id = Some(sc.id.clone());
                                }
                            });
                        });
                    });
                }
            });

        if let Some(p) = run_path {
            self.run_script_path(p);
        }
        if let Some(id) = remove_store_id {
            self.store_start_op(id, None);
        }
    }

    /// Pacotes instalados compatíveis que possuem versão nova no catálogo.
    fn store_updatable_packages(&self, current: &str) -> Vec<StorePackage> {
        let Some(index) = &self.store.index else {
            return Vec::new();
        };
        index
            .packages
            .iter()
            .filter(|c| {
                c.compatible_with(current)
                    && self.store.installed.iter().any(|i| {
                        i.package.id == c.id
                            && store::compare_versions(&c.versao, &i.package.versao)
                                == Ordering::Greater
                    })
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(id: &str, versao: &str, tipo: PackageKind) -> StorePackage {
        StorePackage {
            id: id.into(),
            nome: format!("Pacote {id}"),
            descricao: "Faz algo útil".into(),
            versao: versao.into(),
            tipo,
            autor: "Neoveg".into(),
            licenca: "MIT".into(),
            fonte: "original".into(),
            neoveg_min: "0.1.0".into(),
            entrada: "S.cs".into(),
            arquivos: Vec::new(),
            tags: vec!["marcadores".into()],
        }
    }

    #[test]
    fn busca_filtro_tipo_e_atualizacao_da_linha() {
        let p = pkg("gap-closer", "1.0.0", PackageKind::Extension);
        assert!(matches_search(&p, ""));
        assert!(matches_search(&p, "ÚTIL"));
        assert!(matches_search(&p, "gap-closer"));
        assert!(matches_search(&p, "marcador"));
        assert!(!matches_search(&p, "inexistente"));

        assert!(KindFilter::All.matches(PackageKind::Extension));
        assert!(KindFilter::Extensions.matches(PackageKind::Extension));
        assert!(!KindFilter::ScriptsCs.matches(PackageKind::Extension));
        assert!(KindFilter::ScriptsCs.matches(PackageKind::ScriptCs));
        assert!(KindFilter::ScriptsPy.matches(PackageKind::ScriptPy));

        let row = Row {
            catalog: Some(pkg("a", "1.2.0", PackageKind::ScriptCs)),
            installed: Some(InstalledPackage {
                package: pkg("a", "1.0.0", PackageKind::ScriptCs),
                dir: PathBuf::from("x"),
            }),
        };
        assert!(row.has_update());
        let row = Row {
            catalog: Some(pkg("a", "1.0.0", PackageKind::ScriptCs)),
            installed: Some(InstalledPackage {
                package: pkg("a", "1.0.0", PackageKind::ScriptCs),
                dir: PathBuf::from("x"),
            }),
        };
        assert!(!row.has_update());
        assert!(open_url("file:///c:/windows").is_err());
    }

    #[test]
    fn descoberta_e_instalacao_local_de_extensoes_e_scripts() {
        let tmp = std::env::temp_dir().join(format!("neoveg_ext_mgr_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let ext_dir = tmp.join("extensions");
        let scripts_dir = tmp.join("scripts");
        let src_cs = tmp.join("MeuTeste.cs");
        std::fs::create_dir_all(&tmp).expect("dir tmp");
        std::fs::write(&src_cs, "// teste").expect("escreve cs");

        let ext_id = install_local_extension_file(&src_cs, &ext_dir).expect("instala extensao");
        assert_eq!(ext_id, "meuteste");
        let exts = collect_managed_extensions(&ext_dir, &[]);
        assert_eq!(exts.len(), 1);
        assert_eq!(exts[0].id, "meuteste");

        let sc_name = install_local_script_file(&src_cs, &scripts_dir).expect("instala script");
        assert_eq!(sc_name, "MeuTeste.cs");
        let scripts = collect_managed_scripts(&scripts_dir, &[]);
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0].name, "MeuTeste");

        // Arquivo com extensão inválida é rejeitado com erro recuperável
        let bad = tmp.join("invalido.exe");
        std::fs::write(&bad, b"MZ").expect("escreve exe");
        assert!(install_local_extension_file(&bad, &ext_dir).is_err());
        assert!(install_local_script_file(&bad, &scripts_dir).is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
